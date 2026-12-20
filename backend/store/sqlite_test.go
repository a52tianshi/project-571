package store

import (
	"testing"
	"time"
)

func TestAuthAndIdempotentMatchSettlement(t *testing.T) {
	st, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open memory sqlite: %v", err)
	}
	defer st.Close()

	// 1. 注册并校验会话
	user, token, err := st.Register("commander_lin", "secret571")
	if err != nil {
		t.Fatalf("Register failed: %v", err)
	}
	if user.ID <= 0 || token == "" {
		t.Fatalf("invalid user/token: %+v, %q", user, token)
	}

	authed, ok := st.Authenticate(token)
	if !ok || authed.Username != "commander_lin" {
		t.Fatalf("Authenticate failed: ok=%v, user=%+v", ok, authed)
	}

	// 2. 错误密码拒绝，正确密码登录成功
	if _, _, err := st.Login("commander_lin", "wrong"); err == nil {
		t.Fatalf("expected wrong password to fail")
	}
	_, token2, err := st.Login("commander_lin", "secret571")
	if err != nil || token2 == "" {
		t.Fatalf("Login failed: %v", err)
	}

	// 3. 结算入库且同一 match_id 幂等不重复累加胜场
	rec := MatchRecord{
		ID:               "match-001",
		UserID:           user.ID,
		ScenarioTitle:    "571号作战：高地争夺战",
		Winner:           "blue",
		WinReason:        "歼灭敌方全部步兵主力",
		Ticks:            42,
		UnitsLost:        1,
		EnemiesDestroyed: 6,
		StartedAt:        time.Now().Add(-1 * time.Minute),
		SettledAt:        time.Now(),
	}
	inserted, err := st.SettleMatch(rec)
	if err != nil || !inserted {
		t.Fatalf("first SettleMatch: inserted=%v, err=%v", inserted, err)
	}
	insertedAgain, err := st.SettleMatch(rec)
	if err != nil || insertedAgain {
		t.Fatalf("duplicate SettleMatch should be ignored: inserted=%v, err=%v", insertedAgain, err)
	}

	after, ok := st.Authenticate(token2)
	if !ok || after.Wins != 1 || after.Losses != 0 {
		t.Fatalf("expected wins=1 losses=0, got %+v", after)
	}

	history, err := st.ListUserMatches(user.ID, 10)
	if err != nil || len(history) != 1 || history[0].Ticks != 42 {
		t.Fatalf("unexpected match history: %+v, err=%v", history, err)
	}
}
