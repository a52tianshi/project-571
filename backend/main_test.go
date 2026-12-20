package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"project-571/backend/engine"
	"project-571/backend/store"
)

func TestInMemoryMatchAndSQLiteSettlementFlow(t *testing.T) {
	st, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()

	srv := NewServer(st, "")

	// 1. 注册账号并拿到会话 Cookie
	regBody := []byte(`{"username":"marshal_chen","password":"p571pass"}`)
	req := httptest.NewRequest(http.MethodPost, "/api/auth/register", bytes.NewReader(regBody))
	rec := httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("register got %d: %s", rec.Code, rec.Body.String())
	}
	cookies := rec.Result().Cookies()
	if len(cookies) == 0 {
		t.Fatalf("expected session cookie")
	}
	authCookie := cookies[0]

	// 2. 纯内存对局下令并推进 2 个脉冲回合（不写数据库）
	target := engine.OffsetToAxial(5, 4)
	orderPayload, _ := json.Marshal(map[string]any{
		"unit_ids": []string{"b-mrt-1", "b-art-1"},
		"q":        target.Q,
		"r":        target.R,
	})
	req = httptest.NewRequest(http.MethodPost, "/api/order", bytes.NewReader(orderPayload))
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/order got %d: %s", rec.Code, rec.Body.String())
	}

	req = httptest.NewRequest(http.MethodPost, "/api/tick", bytes.NewReader([]byte(`{"steps":2}`)))
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/tick got %d", rec.Code)
	}
	var game engine.GameState
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if game.Tick != 2 || game.Settled {
		t.Fatalf("expected active unsettled match at tick 2, got tick=%d settled=%v", game.Tick, game.Settled)
	}

	// 此时结算历史应仍为空（证明对局过程中未落库结算）
	req = httptest.NewRequest(http.MethodGet, "/api/matches/history", nil)
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	var histResp struct {
		Records []store.MatchRecord `json:"records"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &histResp)
	if len(histResp.Records) != 0 {
		t.Fatalf("expected 0 records while match in progress, got %d", len(histResp.Records))
	}

	// 3. 触发本局结算归档（/api/surrender），验证写入 SQLite 结算表且更新玩家战绩
	req = httptest.NewRequest(http.MethodPost, "/api/surrender", nil)
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/surrender got %d", rec.Code)
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if !game.Settled || game.Winner != engine.FactionRed {
		t.Fatalf("expected settled match, got settled=%v winner=%s", game.Settled, game.Winner)
	}

	req = httptest.NewRequest(http.MethodGet, "/api/matches/history", nil)
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	_ = json.Unmarshal(rec.Body.Bytes(), &histResp)
	if len(histResp.Records) != 1 || histResp.Records[0].Ticks != 2 {
		t.Fatalf("expected 1 settled match record with 2 ticks, got %+v", histResp.Records)
	}
}
