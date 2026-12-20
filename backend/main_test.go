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

	// 1. PvE 模式给 100v100 中的蓝步兵与蓝炮兵下令并推进 2 回合
	target := engine.OffsetToAxial(15, 10)
	orderPayload, _ := json.Marshal(map[string]any{
		"unit_ids": []string{"b-inf-001", "b-art-01"},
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
	if game.Tick != 2 || game.Mode != engine.ModePvE || game.BlueUnits != 100 || game.RedUnits != 100 {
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

	// 3. 切换为 AI vs AI (eve) 模式，验证 100 vs 100 初始化
	req = httptest.NewRequest(http.MethodPost, "/api/reset", bytes.NewReader([]byte(`{"mode":"eve"}`)))
	req.AddCookie(authCookie)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	_ = json.Unmarshal(rec.Body.Bytes(), &game)
	if game.Mode != engine.ModeEvE || game.BlueUnits != 100 || game.RedUnits != 100 {
		t.Fatalf("expected EvE 100v100 reset, got mode=%s blue=%d red=%d", game.Mode, game.BlueUnits, game.RedUnits)
	}
}

func TestResetHonorsUnitsPerSideAndKeepsItAcrossResets(t *testing.T) {
	st, err := store.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	srv := NewServer(st, "")
	post := func(body string) engine.GameState {
		req := httptest.NewRequest(http.MethodPost, "/api/reset", bytes.NewReader([]byte(body)))
		rec := httptest.NewRecorder()
		srv.ServeHTTP(rec, req)
		var g engine.GameState
		if err := json.Unmarshal(rec.Body.Bytes(), &g); err != nil {
			t.Fatal(err)
		}
		return g
	}
	if g := post(`{"mode":"eve","units_per_side":250}`); g.BlueUnits != 250 || g.RedUnits != 250 || g.UnitsPerSide != 250 {
		t.Fatalf("want 250v250, got %d v %d (per_side=%d)", g.BlueUnits, g.RedUnits, g.UnitsPerSide)
	}
	// 不再显式指定规模时沿用上一局
	if g := post(`{}`); g.UnitsPerSide != 250 {
		t.Fatalf("size should persist across resets, got %d", g.UnitsPerSide)
	}
	// 超上限被夹住
	if g := post(`{"units_per_side":999999}`); g.UnitsPerSide != engine.MaxUnitsPerSide {
		t.Fatalf("size should clamp to %d, got %d", engine.MaxUnitsPerSide, g.UnitsPerSide)
	}
}
