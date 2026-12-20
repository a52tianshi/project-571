package engine

import "testing"

func BenchmarkStep100v100EvE(b *testing.B) {
	w := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if w.Snapshot().Winner != "" {
			b.StopTimer()
			w = NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
			b.StartTimer()
		}
		w.Step()
	}
}
