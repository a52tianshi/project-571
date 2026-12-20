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

func TestInMemoryMatchModesAndSQLiteSettlementFlow(t *testing.T) {
	st, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()

	srv := NewServer(st, "")

	regBody := []byte(`{"username":"marshal_chen","password":"p571pass"}`)
	req := httptest.NewRequest(http.MethodPost, "/api/auth/register", bytes.NewReader(regBody))
	rec := httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("register got %d: %s", rec.Code, rec.Body.String())
	}
	authCookie := rec.Result().Cookies()[0]

	// 1. PvE 模式给蓝步兵与蓝炮兵下令并推进 2 回合
	target := engine.OffsetToAxial(8, 4)
	orderPayload, _ := json.Marshal(map[string]any{
		"unit_ids": []string{"b-inf-01", "b-art-01"},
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
	var game engine.GameState
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if game.Tick != 2 || game.Mode != engine.ModePvE || game.BlueUnits != 24 || game.RedUnits != 24 {
		t.Fatalf("unexpected PvE state: tick=%d mode=%s blue=%d red=%d", game.Tick, game.Mode, game.BlueUnits, game.RedUnits)
	}

	// 2. PvE 收兵结算写入 SQLite
	req = httptest.NewRequest(http.MethodPost, "/api/surrender", nil)
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if !game.Settled {
		t.Fatalf("expected PvE match settled")
	}

	// 3. 切换为 AI vs AI (eve) 模式并推进，不计入个人 SQLite 结算
	req = httptest.NewRequest(http.MethodPost, "/api/reset", bytes.NewReader([]byte(`{"mode":"eve"}`)))
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if game.Mode != engine.ModeEvE || game.BlueUnits != 24 {
		t.Fatalf("expected EvE mode reset, got mode=%s blue=%d", game.Mode, game.BlueUnits)
	}
}
