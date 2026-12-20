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
)

type Server struct {
	mu       sync.Mutex
	world    *engine.World
	distRoot string
}

func NewServer(distRoot string) *Server {
	return &Server{
		world:    engine.NewSalientScenario(),
		distRoot: distRoot,
	}
}

func (s *Server) currentWorld() *engine.World {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.world
}

func (s *Server) resetWorld() engine.GameState {
	s.mu.Lock()
	s.world = engine.NewSalientScenario()
	w := s.world
	s.mu.Unlock()
	return w.Snapshot()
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

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path

	switch {
	case path == "/api/state" && r.Method == http.MethodGet:
		writeJSON(w, http.StatusOK, s.currentWorld().Snapshot())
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
		world := s.currentWorld()
		var state engine.GameState
		for i := 0; i < req.Steps; i++ {
			state = world.Step()
		}
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/order" && r.Method == http.MethodPost:
		var req struct {
			UnitID string `json:"unit_id"`
			Q      int    `json:"q"`
			R      int    `json:"r"`
			Hold   bool   `json:"hold"`
		}
		if err := decodeBody(r, &req); err != nil || strings.TrimSpace(req.UnitID) == "" {
			writeErr(w, http.StatusBadRequest, "请求参数无效：需要 unit_id 与目标坐标")
			return
		}
		state, err := s.currentWorld().IssueOrder(req.UnitID, engine.Axial{Q: req.Q, R: req.R}, req.Hold)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/template" && r.Method == http.MethodPost:
		var req struct {
			ID         string                 `json:"id"`
			Name       string                 `json:"name"`
			Battalions []engine.BattalionType `json:"battalions"`
		}
		if err := decodeBody(r, &req); err != nil || strings.TrimSpace(req.ID) == "" {
			writeErr(w, http.StatusBadRequest, "请求参数无效：需要模板 id 与 battalions 列表")
			return
		}
		state, err := s.currentWorld().UpdateTemplate(req.ID, req.Name, req.Battalions)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, state)
		return

	case path == "/api/reset" && r.Method == http.MethodPost:
		writeJSON(w, http.StatusOK, s.resetWorld())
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
	http.Error(w, "前端静态资源尚未构建，请先在 frontend 目录执行 npm run build（或启动 npm run dev）", http.StatusNotFound)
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
	candidates := []string{"frontend/dist", "../frontend/dist"}
	for _, c := range candidates {
		if info, err := os.Stat(c); err == nil && info.IsDir() {
			return c
		}
	}
	return "../frontend/dist"
}

func main() {
	host := getenv("P571_HOST", "127.0.0.1")
	port := getenv("P571_PORT", "5710")
	srv := NewServer(findDistRoot())

	fmt.Printf("Project 571 Tactical Command Server: http://%s:%s\n", host, port)
	httpServer := &http.Server{
		Addr:              host + ":" + port,
		Handler:           srv,
		ReadHeaderTimeout: 3 * time.Second,
		WriteTimeout:      10 * time.Second,
		MaxHeaderBytes:    16384,
	}
	log.Fatal(httpServer.ListenAndServe())
}
