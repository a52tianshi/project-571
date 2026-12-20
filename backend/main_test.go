package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"project-571/backend/engine"
)

func TestStateOrderAndTickEndpoints(t *testing.T) {
	srv := NewServer("")

	// 1. GET /api/state
	req := httptest.NewRequest(http.MethodGet, "/api/state", nil)
	rec := httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("GET /api/state got %d", rec.Code)
	}
	var st engine.GameState
	if err := json.Unmarshal(rec.Body.Bytes(), &st); err != nil {
		t.Fatalf("unmarshal state: %v", err)
	}
	if st.Tick != 0 || len(st.Tiles) != 140 || len(st.Units) == 0 {
		t.Fatalf("unexpected initial state: tick=%d tiles=%d units=%d", st.Tick, len(st.Tiles), len(st.Units))
	}

	// 2. POST /api/order 给北翼第 1 装甲突击师下达穿插杜布诺枢纽 (8,4) 的训令
	target := engine.OffsetToAxial(8, 4)
	body, _ := json.Marshal(map[string]any{
		"unit_id": "b-arm-1",
		"q":       target.Q,
		"r":       target.R,
	})
	req = httptest.NewRequest(http.MethodPost, "/api/order", bytes.NewReader(body))
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/order got %d: %s", rec.Code, rec.Body.String())
	}

	// 3. POST /api/tick 推进 2 回合
	req = httptest.NewRequest(http.MethodPost, "/api/tick", bytes.NewReader([]byte(`{"steps":2}`)))
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/tick got %d", rec.Code)
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &st); err != nil {
		t.Fatal(err)
	}
	if st.Tick != 2 {
		t.Fatalf("expected tick 2, got %d", st.Tick)
	}

	// 4. POST /api/reset 重置战役
	req = httptest.NewRequest(http.MethodPost, "/api/reset", nil)
	rec = httptest.NewRecorder()
	srv.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("POST /api/reset got %d", rec.Code)
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &st); err != nil {
		t.Fatal(err)
	}
	if st.Tick != 0 {
		t.Fatalf("expected reset tick 0, got %d", st.Tick)
	}
}
