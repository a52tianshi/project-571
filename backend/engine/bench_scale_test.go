package engine

import (
	"fmt"
	"testing"
)

// 每档规模下 EvE 单步耗时；战斗结束后自动重开，保证测到的是接敌态而非空转。
func BenchmarkStepScaled(b *testing.B) {
	for _, n := range []int{100, 250, 500, 1000, 2500} {
		b.Run(fmt.Sprintf("%dv%d", n, n), func(b *testing.B) {
			w := NewScaledScenario(ModeEvE, AISpearhead, AIDispersed, n)
			b.ReportAllocs()
			b.ResetTimer()
			for i := 0; i < b.N; i++ {
				if w.Winner != "" {
					b.StopTimer()
					w = NewScaledScenario(ModeEvE, AISpearhead, AIDispersed, n)
					b.StartTimer()
				}
				w.Step()
			}
		})
	}
}

func BenchmarkStep100v100EvE(b *testing.B) {
	w := NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if w.Winner != "" {
			b.StopTimer()
			w = NewBattleScenario(ModeEvE, AISpearhead, AIDispersed)
			b.StartTimer()
		}
		w.Step()
	}
}
