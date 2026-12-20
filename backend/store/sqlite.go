package store

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	_ "modernc.org/sqlite"
)

// Store 仅负责低频持久化数据：账号注册/登录会话、以及单局结束后的战役结算记录。
// 单局进行中的脉冲推演、寻路、交战全在内存中完成，绝不访问 Store。
type Store struct {
	db *sql.DB
}

type User struct {
	ID        int64     `json:"id"`
	Username  string    `json:"username"`
	Wins      int       `json:"wins"`
	Losses    int       `json:"losses"`
	CreatedAt time.Time `json:"created_at"`
}

type MatchRecord struct {
	ID               string    `json:"id"`
	UserID           int64     `json:"user_id"`
	ScenarioTitle    string    `json:"scenario_title"`
	Winner           string    `json:"winner"` // "blue" | "red"
	WinReason        string    `json:"win_reason"`
	Ticks            int       `json:"ticks"`
	UnitsLost        int       `json:"units_lost"`
	EnemiesDestroyed int       `json:"enemies_destroyed"`
	StartedAt        time.Time `json:"started_at"`
	SettledAt        time.Time `json:"settled_at"`
}

func Open(dbPath string) (*Store, error) {
	if dbPath != ":memory:" {
		if err := os.MkdirAll(filepath.Dir(dbPath), 0o755); err != nil {
			return nil, fmt.Errorf("创建数据库目录失败: %w", err)
		}
	}
	db, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return nil, fmt.Errorf("打开 SQLite 失败: %w", err)
	}
	// SQLite 单写连接最稳，彻底避免并发写锁冲突
	db.SetMaxOpenConns(1)

	s := &Store{db: db}
	if err := s.migrate(); err != nil {
		_ = db.Close()
		return nil, err
	}
	return s, nil
}

func (s *Store) Close() error {
	return s.db.Close()
}

func (s *Store) migrate() error {
	schema := `
	PRAGMA journal_mode = WAL;
	PRAGMA foreign_keys = ON;
	PRAGMA busy_timeout = 5000;

	CREATE TABLE IF NOT EXISTS users (
		id            INTEGER PRIMARY KEY AUTOINCREMENT,
		username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
		password_hash TEXT NOT NULL,
		wins          INTEGER NOT NULL DEFAULT 0,
		losses        INTEGER NOT NULL DEFAULT 0,
		created_at    DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
	);

	CREATE TABLE IF NOT EXISTS sessions (
		token      TEXT PRIMARY KEY,
		user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
		expires_at DATETIME NOT NULL
	);

	CREATE TABLE IF NOT EXISTS match_records (
		id                TEXT PRIMARY KEY,
		user_id           INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
		scenario_title    TEXT NOT NULL,
		winner            TEXT NOT NULL,
		win_reason        TEXT NOT NULL,
		ticks             INTEGER NOT NULL,
		units_lost        INTEGER NOT NULL,
		enemies_destroyed INTEGER NOT NULL,
		started_at        DATETIME NOT NULL,
		settled_at        DATETIME NOT NULL
	);

	CREATE INDEX IF NOT EXISTS idx_match_records_user ON match_records(user_id, settled_at DESC);
	`
	_, err := s.db.Exec(schema)
	return err
}

func hashPassword(password string) (string, error) {
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return "", err
	}
	dk := deriveKey([]byte(password), salt)
	return hex.EncodeToString(salt) + ":" + hex.EncodeToString(dk), nil
}

func verifyPassword(password, encoded string) bool {
	parts := strings.Split(encoded, ":")
	if len(parts) != 2 {
		return false
	}
	salt, err1 := hex.DecodeString(parts[0])
	want, err2 := hex.DecodeString(parts[1])
	if err1 != nil || err2 != nil {
		return false
	}
	got := deriveKey([]byte(password), salt)
	return hmac.Equal(got, want)
}

func deriveKey(password, salt []byte) []byte {
	mac := hmac.New(sha256.New, password)
	mac.Write(salt)
	sum := mac.Sum(nil)
	for i := 0; i < 8192; i++ {
		h := sha256.Sum256(append(sum, salt...))
		sum = h[:]
	}
	return sum
}

func randomToken() (string, error) {
	buf := make([]byte, 32)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return hex.EncodeToString(buf), nil
}

func (s *Store) Register(username, password string) (User, string, error) {
	username = strings.TrimSpace(username)
	if len(username) < 2 || len(username) > 24 {
		return User{}, "", errors.New("代号长度需在 2 到 24 个字符之间")
	}
	if len(password) < 4 {
		return User{}, "", errors.New("密码长度至少需要 4 位")
	}
	pwHash, err := hashPassword(password)
	if err != nil {
		return User{}, "", err
	}
	now := time.Now().UTC()
	res, err := s.db.Exec(
		`INSERT INTO users (username, password_hash, created_at) VALUES (?, ?, ?)`,
		username, pwHash, now,
	)
	if err != nil {
		if strings.Contains(strings.ToLower(err.Error()), "unique") {
			return User{}, "", errors.New("该指挥官代号已被注册")
		}
		return User{}, "", err
	}
	uid, _ := res.LastInsertId()
	token, err := s.createSession(uid)
	if err != nil {
		return User{}, "", err
	}
	u := User{ID: uid, Username: username, CreatedAt: now}
	return u, token, nil
}

func (s *Store) Login(username, password string) (User, string, error) {
	username = strings.TrimSpace(username)
	var u User
	var pwHash string
	err := s.db.QueryRow(
		`SELECT id, username, password_hash, wins, losses, created_at FROM users WHERE username = ?`,
		username,
	).Scan(&u.ID, &u.Username, &pwHash, &u.Wins, &u.Losses, &u.CreatedAt)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return User{}, "", errors.New("指挥官代号或密码错误")
		}
		return User{}, "", err
	}
	if !verifyPassword(password, pwHash) {
		return User{}, "", errors.New("指挥官代号或密码错误")
	}
	token, err := s.createSession(u.ID)
	if err != nil {
		return User{}, "", err
	}
	return u, token, nil
}

func (s *Store) createSession(userID int64) (string, error) {
	token, err := randomToken()
	if err != nil {
		return "", err
	}
	expires := time.Now().UTC().Add(30 * 24 * time.Hour)
	_, err = s.db.Exec(
		`INSERT INTO sessions (token, user_id, expires_at) VALUES (?, ?, ?)`,
		token, userID, expires,
	)
	return token, err
}

func (s *Store) Logout(token string) error {
	if token == "" {
		return nil
	}
	_, err := s.db.Exec(`DELETE FROM sessions WHERE token = ?`, token)
	return err
}

func (s *Store) Authenticate(token string) (User, bool) {
	if token == "" {
		return User{}, false
	}
	var u User
	var expires time.Time
	err := s.db.QueryRow(
		`SELECT u.id, u.username, u.wins, u.losses, u.created_at, s.expires_at
		 FROM sessions s JOIN users u ON u.id = s.user_id
		 WHERE s.token = ?`,
		token,
	).Scan(&u.ID, &u.Username, &u.Wins, &u.Losses, &u.CreatedAt, &expires)
	if err != nil || time.Now().UTC().After(expires) {
		return User{}, false
	}
	return u, true
}

// SettleMatch 在单局结束时落库结算记录，并原子更新玩家的胜负场次。
// 通过 match_records 主键保证幂等：同一局重复调用不会重复记分。
func (s *Store) SettleMatch(rec MatchRecord) (bool, error) {
	if rec.ID == "" || rec.UserID <= 0 {
		return false, errors.New("无效的对局结算参数")
	}
	if rec.SettledAt.IsZero() {
		rec.SettledAt = time.Now().UTC()
	}
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback() }()

	res, err := tx.Exec(
		`INSERT OR IGNORE INTO match_records
		 (id, user_id, scenario_title, winner, win_reason, ticks, units_lost, enemies_destroyed, started_at, settled_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		rec.ID, rec.UserID, rec.ScenarioTitle, rec.Winner, rec.WinReason,
		rec.Ticks, rec.UnitsLost, rec.EnemiesDestroyed, rec.StartedAt.UTC(), rec.SettledAt.UTC(),
	)
	if err != nil {
		return false, err
	}
	affected, _ := res.RowsAffected()
	if affected == 0 {
		return false, nil
	}

	if rec.Winner == "blue" {
		_, err = tx.Exec(`UPDATE users SET wins = wins + 1 WHERE id = ?`, rec.UserID)
	} else {
		_, err = tx.Exec(`UPDATE users SET losses = losses + 1 WHERE id = ?`, rec.UserID)
	}
	if err != nil {
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return true, nil
}

func (s *Store) ListUserMatches(userID int64, limit int) ([]MatchRecord, error) {
	if limit <= 0 || limit > 50 {
		limit = 15
	}
	rows, err := s.db.Query(
		`SELECT id, user_id, scenario_title, winner, win_reason, ticks, units_lost, enemies_destroyed, started_at, settled_at
		 FROM match_records WHERE user_id = ? ORDER BY settled_at DESC LIMIT ?`,
		userID, limit,
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var list []MatchRecord
	for rows.Next() {
		var r MatchRecord
		if err := rows.Scan(
			&r.ID, &r.UserID, &r.ScenarioTitle, &r.Winner, &r.WinReason,
			&r.Ticks, &r.UnitsLost, &r.EnemiesDestroyed, &r.StartedAt, &r.SettledAt,
		); err != nil {
			return nil, err
		}
		list = append(list, r)
	}
	return list, rows.Err()
}
