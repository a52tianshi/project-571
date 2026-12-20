package main

import (
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"project-571/backend/engine"
	"project-571/backend/store"
)

const sessionCookieName = "p571_session"

type Server struct {
	mu       sync.Mutex
	store    *store.Store
	sessions map[string]store.User
	matches  map[string]*engine.World
	distRoot string
}

func NewServer(st *store.Store, distRoot string) *Server {
	return &Server{
		store:    st,
		sessions: make(map[string]store.User),
		matches:  make(map[string]*engine.World),
		distRoot: distRoot,
	}
}

func readSessionToken(r *http.Request) string {
	if c, err := r.Cookie(sessionCookieName); err == nil && c.Value != "" {
		return c.Value
	}
	if auth := r.Header.Get("Authorization"); strings.HasPrefix(auth, "Bearer ") {
		return strings.TrimSpace(strings.TrimPrefix(auth, "Bearer "))
	}
	return ""
}

func (s *Server) currentUser(r *http.Request) (store.User, bool) {
	token := readSessionToken(r)
	if token == "" {
		return store.User{}, false
	}
	s.mu.Lock()
	if u, ok := s.sessions[token]; ok {
		s.mu.Unlock()
		return u, true
	}
	s.mu.Unlock()

	if s.store == nil {
		return store.User{}, false
	}
	u, ok := s.store.Authenticate(token)
	if ok {
		s.mu.Lock()
		s.sessions[token] = u
		s.mu.Unlock()
	}
	return u, ok
}

func matchBucketKey(u store.User, loggedIn bool) string {
	if loggedIn {
		return fmt.Sprintf("user:%d", u.ID)
	}
	return "guest"
}

func (s *Server) getOrCreateMatch(r *http.Request) (*engine.World, store.User, bool) {
	u, loggedIn := s.currentUser(r)
	key := matchBucketKey(u, loggedIn)

	s.mu.Lock()
	defer s.mu.Unlock()
	w, exists := s.matches[key]
	if !exists {
		w = engine.NewBattleScenario(engine.ModePvE, engine.AISpearhead, engine.AIDispersed)
		s.matches[key] = w
	}
	return w, u, loggedIn
}

func (s *Server) resetMatch(r *http.Request, requestedMode engine.GameMode, blueAI, redAI engine.AIDoctrine, unitsPerSide int) engine.GameState {
	u, loggedIn := s.currentUser(r)
	key := matchBucketKey(u, loggedIn)

	s.mu.Lock()
	mode := requestedMode
	prevBlue := engine.AISpearhead
	prevRed := engine.AIDispersed
	prevSize := engine.DefaultUnitsPerSide
	if prev, ok := s.matches[key]; ok {
		snap := prev.Snapshot()
		prevBlue = snap.BlueAI
		prevRed = snap.RedAI
		prevSize = snap.UnitsPerSide
		if mode != engine.ModePvE && mode != engine.ModeEvE {
			mode = snap.Mode
		}
	} else if mode != engine.ModePvE && mode != engine.ModeEvE {
		mode = engine.ModePvE
	}
	bDoc := engine.NormalizeDoctrine(blueAI, prevBlue)
	rDoc := engine.NormalizeDoctrine(redAI, prevRed)
	size := prevSize
	if unitsPerSide > 0 {
		size = unitsPerSide // NewScaledScenario 内部会夹到 [10, MaxUnitsPerSide]
	}
	w := engine.NewScaledScenario(mode, bDoc, rDoc, size)
	s.matches[key] = w
	s.mu.Unlock()
	return w.Snapshot()
}

func (s *Server) maybeSettleMatch(w *engine.World, u store.User, loggedIn bool) engine.GameState {
	snap := w.Snapshot()
	if snap.Mode != engine.ModePvE || !loggedIn || s.store == nil {
		return snap
	}
	st, shouldPersist := w.MarkSettled()
	if !shouldPersist {
		return st
	}
	inserted, err := s.store.SettleMatch(store.MatchRecord{
		ID:               st.MatchID,
		UserID:           u.ID,
		ScenarioTitle:    st.ScenarioTitle,
		Winner:           string(st.Winner),
		WinReason:        st.WinReason,
		Ticks:            st.Tick,
		UnitsLost:        st.BlueLost,
		EnemiesDestroyed: st.RedDestroyed,
		StartedAt:        st.StartedAt,
		SettledAt:        time.Now().UTC(),
	})
	if err != nil {
		log.Printf("settle match %s error: %v", st.MatchID, err)
		return st
	}
	if inserted {
		s.mu.Lock()
		for tok, cached := range s.sessions {
			if cached.ID == u.ID {
				if st.Winner == engine.FactionBlue {
					cached.Wins++
				} else {
					cached.Losses++
				}
				s.sessions[tok] = cached
			}
		}
		s.mu.Unlock()
	}
	return st
}

var contentTypes = map[string]string{
	".html":  "text/html; charset=utf-8",
	".js":    "text/javascript; charset=utf-8",
	".css":   "text/css; charset=utf-8",
	".svg":   "image/svg+xml",
	".woff2": "font/woff2",
	".png":   "image/png",
}

func writeJSON(w http.ResponseWriter, status int, payload any) {
	data, err := json.Marshal(payload)
	if err != nil {
		http.Error(w, `{"error":"序列化失败"}`, http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.WriteHeader(status)
	_, _ = w.Write(data)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

func decodeBody(r *http.Request, dst any) error {
	defer r.Body.Close()
	dec := json.NewDecoder(io.LimitReader(r.Body, 1<<16))
	return dec.Decode(dst)
}

func setSessionCookie(w http.ResponseWriter, token string) {
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookieName,
		Value:    token,
		Path:     "/",
		HttpOnly: true,
		SameSite: http.SameSiteLaxMode,
		MaxAge:   30 * 24 * 3600,
	})
}

func clearSessionCookie(w http.ResponseWriter) {
	http.SetCookie(w, &http.Cookie{
		Name:     sessionCookieName,
		Value:    "",
		Path:     "/",
		HttpOnly: true,
		MaxAge:   -1,
	})
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path

	switch {
	case path == "/api/auth/me" && r.Method == http.MethodGet:
		if u, ok := s.currentUser(r); ok {
			writeJSON(w, http.StatusOK, map[string]any{"user": u})
		} else {
			writeJSON(w, http.StatusOK, map[string]any{"user": nil})
		}
		return

	case path == "/api/auth/register" && r.Method == http.MethodPost:
		var req struct {
			Username string `json:"username"`
			Password string `json:"password"`
		}
		if err := decodeBody(r, &req); err != nil {
			writeErr(w, http.StatusBadRequest, "无效的注册请求")
			return
		}
		u, token, err := s.store.Register(req.Username, req.Password)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		s.attachGuestMatchIfEmpty(u)
		s.mu.Lock()
		s.sessions[token] = u
		s.mu.Unlock()
		setSessionCookie(w, token)
		writeJSON(w, http.StatusOK, map[string]any{"user": u})
		return

	case path == "/api/auth/login" && r.Method == http.MethodPost:
		var req struct {
			Username string `json:"username"`
			Password string `json:"password"`
		}
		if err := decodeBody(r, &req); err != nil {
			writeErr(w, http.StatusBadRequest, "无效的登录请求")
			return
		}
		u, token, err := s.store.Login(req.Username, req.Password)
		if err != nil {
			writeErr(w, http.StatusUnauthorized, err.Error())
			return
		}
		s.attachGuestMatchIfEmpty(u)
		s.mu.Lock()
		s.sessions[token] = u
		s.mu.Unlock()
		setSessionCookie(w, token)
		writeJSON(w, http.StatusOK, map[string]any{"user": u})
		return

	case path == "/api/auth/logout" && r.Method == http.MethodPost:
		token := readSessionToken(r)
		if token != "" {
			s.mu.Lock()
			delete(s.sessions, token)
			s.mu.Unlock()
			if s.store != nil {
				_ = s.store.Logout(token)
			}
		}
		clearSessionCookie(w)
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		return

	case path == "/api/matches/history" && r.Method == http.MethodGet:
		u, ok := s.currentUser(r)
		if !ok || s.store == nil {
			writeJSON(w, http.StatusOK, map[string]any{"records": []store.MatchRecord{}})
			return
		}
		recs, err := s.store.ListUserMatches(u.ID, 15)
		if err != nil {
			writeErr(w, http.StatusInternalServerError, "读取结算历史失败")
			return
		}
		if recs == nil {
			recs = []store.MatchRecord{}
		}
		writeJSON(w, http.StatusOK, map[string]any{"records": recs})
		return

	case path == "/api/state" && r.Method == http.MethodGet:
		world, _, _ := s.getOrCreateMatch(r)
		writeJSON(w, http.StatusOK, world.Snapshot())
		return

	case path == "/api/tick" && r.Method == http.MethodPost:
		var req struct {
			Steps int `json:"steps"`
		}
		_ = decodeBody(r, &req)
		if req.Steps <= 0 {
			req.Steps = 1
		}
		if req.Steps > 20 {
			req.Steps = 20
		}
		world, u, loggedIn := s.getOrCreateMatch(r)
		var state engine.GameState
		for i := 0; i < req.Steps; i++ {
			state = world.Step()
			if state.Winner != "" {
				break
			}
		}
		if state.Winner != "" {
			state = s.maybeSettleMatch(world, u, loggedIn)
		}
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/order" && r.Method == http.MethodPost:
		var req struct {
			UnitID  string   `json:"unit_id"`
			UnitIDs []string `json:"unit_ids"`
			Q       int      `json:"q"`
			R       int      `json:"r"`
			Hold    bool     `json:"hold"`
		}
		if err := decodeBody(r, &req); err != nil {
			writeErr(w, http.StatusBadRequest, "请求参数解析失败")
			return
		}
		ids := req.UnitIDs
		if len(ids) == 0 && strings.TrimSpace(req.UnitID) != "" {
			ids = []string{strings.TrimSpace(req.UnitID)}
		}
		if len(ids) == 0 {
			writeErr(w, http.StatusBadRequest, "需要指定 unit_id 或 unit_ids")
			return
		}
		world, _, _ := s.getOrCreateMatch(r)
		state, err := world.IssueOrder(ids, engine.Axial{Q: req.Q, R: req.R}, req.Hold)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/ai" && r.Method == http.MethodPost:
		var req struct {
			BlueAI engine.AIDoctrine `json:"blue_ai"`
			RedAI  engine.AIDoctrine `json:"red_ai"`
		}
		if err := decodeBody(r, &req); err != nil {
			writeErr(w, http.StatusBadRequest, "请求参数解析失败")
			return
		}
		world, _, _ := s.getOrCreateMatch(r)
		writeJSON(w, http.StatusOK, world.SetDoctrines(req.BlueAI, req.RedAI))
		return

	case path == "/api/surrender" && r.Method == http.MethodPost:
		world, u, loggedIn := s.getOrCreateMatch(r)
		_ = world.Surrender()
		state := s.maybeSettleMatch(world, u, loggedIn)
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/reset" && r.Method == http.MethodPost:
		var req struct {
			Mode   engine.GameMode   `json:"mode"`
			BlueAI engine.AIDoctrine `json:"blue_ai"`
			RedAI  engine.AIDoctrine `json:"red_ai"`
			Size   int               `json:"units_per_side"`
		}
		_ = decodeBody(r, &req)
		writeJSON(w, http.StatusOK, s.resetMatch(r, req.Mode, req.BlueAI, req.RedAI, req.Size))
		return

	case strings.HasPrefix(path, "/api/"):
		writeErr(w, http.StatusNotFound, "未知接口")
		return
	}

	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		http.Error(w, "Method Not Allowed", http.StatusMethodNotAllowed)
		return
	}
	if file, ok := s.resolveStatic(path); ok {
		data, err := os.ReadFile(file)
		if err == nil {
			ct, known := contentTypes[filepath.Ext(file)]
			if !known {
				ct = "application/octet-stream"
			}
			w.Header().Set("Content-Type", ct)
			w.Header().Set("X-Content-Type-Options", "nosniff")
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(data)
			return
		}
	}
	http.Error(w, "前端静态资源尚未构建，请先在 frontend 目录执行 npm run build", http.StatusNotFound)
}

func (s *Server) attachGuestMatchIfEmpty(u store.User) {
	userKey := fmt.Sprintf("user:%d", u.ID)
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, exists := s.matches[userKey]; !exists {
		if guestWorld, hasGuest := s.matches["guest"]; hasGuest {
			s.matches[userKey] = guestWorld
			delete(s.matches, "guest")
		}
	}
}

func (s *Server) resolveStatic(urlPath string) (string, bool) {
	if s.distRoot == "" {
		return "", false
	}
	rel := strings.TrimLeft(urlPath, "/")
	if urlPath == "/" || rel == "" {
		rel = "index.html"
	}
	if rel != "index.html" && !strings.HasPrefix(rel, "assets/") {
		return "", false
	}
	base, err := filepath.EvalSymlinks(s.distRoot)
	if err != nil {
		return "", false
	}
	full, err := filepath.EvalSymlinks(filepath.Join(base, rel))
	if err != nil || !strings.HasPrefix(full, base+string(filepath.Separator)) {
		return "", false
	}
	info, err := os.Stat(full)
	if err != nil || !info.Mode().IsRegular() {
		return "", false
	}
	return full, true
}

func getenv(key, fallback string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return fallback
}

func findDistRoot() string {
	if custom := os.Getenv("P571_DIST"); custom != "" {
		return custom
	}
	for _, c := range []string{"frontend/dist", "../frontend/dist"} {
		if info, err := os.Stat(c); err == nil && info.IsDir() {
			return c
		}
	}
	return "../frontend/dist"
}

func main() {
	host := getenv("P571_HOST", "127.0.0.1")
	port := getenv("P571_PORT", "5710")
	dbPath := getenv("P571_DB", "data/project571.db")

	st, err := store.Open(dbPath)
	if err != nil {
		log.Fatalf("初始化 SQLite 数据库失败: %v", err)
	}
	defer st.Close()

	srv := NewServer(st, findDistRoot())
	fmt.Printf("Project 571 Tactical Server: http://%s:%s (SQLite: %s)\n", host, port, dbPath)
	httpServer := &http.Server{
		Addr:              host + ":" + port,
		Handler:           srv,
		ReadHeaderTimeout: 3 * time.Second,
		WriteTimeout:      10 * time.Second,
		MaxHeaderBytes:    16384,
	}
	log.Fatal(httpServer.ListenAndServe())
}
