use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};
use crate::models::region::RegionConfig;
use crate::models::scroll_mode::{
    clamp_capture_region, ScrollMode, CAPTURE_REGION_X, CAPTURE_REGION_Y, SCROLL_MODES,
};
use crate::models::session::CaptureSession;
use crate::models::setting::default_settings;
use crate::models::window_state::WindowState;
use crate::services::seed_data::default_regions;

const REGION_SELECT_FIELDS: &str = "id, name, category, aspect_ratio, scroll_mode, \
    grid_rows, grid_cols, overlap_x, overlap_y, drag_x, drag_y, \
    capture_region_x, capture_region_y, target_w, target_h, sub_map, created_at, updated_at";

const REGION_INSERT_FIELDS: &str = "name, category, aspect_ratio, scroll_mode, grid_rows, \
    grid_cols, overlap_x, overlap_y, drag_x, drag_y, \
    capture_region_x, capture_region_y, target_w, target_h, sub_map, created_at, updated_at";

fn row_to_region_config(row: &rusqlite::Row<'_>) -> rusqlite::Result<RegionConfig> {
    Ok(RegionConfig {
        id: Some(row.get(0)?), name: row.get(1)?, category: row.get(2)?,
        aspect_ratio: row.get(3)?, scroll_mode: row.get(4)?,
        grid_rows: row.get(5)?, grid_cols: row.get(6)?,
        overlap_x: row.get(7)?, overlap_y: row.get(8)?,
        drag_x: row.get(9)?, drag_y: row.get(10)?,
        capture_region_x: row.get(11)?, capture_region_y: row.get(12)?,
        target_w: row.get(13)?, target_h: row.get(14)?, sub_map: row.get(15)?,
        created_at: row.get(16)?, updated_at: row.get(17)?,
    })
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<CaptureSession> {
    Ok(CaptureSession {
        id: Some(row.get(0)?), started_at: row.get(1)?, finished_at: row.get(2)?,
        region: row.get(3)?, scroll_mode: row.get(4)?,
        grid_rows: row.get(5)?, grid_cols: row.get(6)?, total_shots: row.get(7)?,
        status: row.get(8)?, original_path: row.get(9)?, exported_path: row.get(10)?,
        thumbnail_path: row.get(11)?, screenshot_thumbnail_path: row.get(12)?,
        crop_box: row.get(13)?, output_format: row.get(14)?, jpg_quality: row.get(15)?,
    })
}

pub struct DbState {
    pub conn: Mutex<Connection>,
}

impl DbState {
    fn lock_conn(&self) -> AppResult<std::sync::MutexGuard<'_, rusqlite::Connection>> {
        self.conn.lock().map_err(|e| AppError::new(format!("锁连接失败: {}", e), "LOCK_ERROR"))
    }

    /// 初始化数据库：创建表 + 写入默认数据
    pub fn init(app: &AppHandle) -> AppResult<Self> {
        let app_data_dir = app.path().app_data_dir()
            .map_err(|e| AppError::new(format!("无法获取 app_data_dir: {}", e), "PATH_ERROR"))?;
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|e| AppError::new(format!("创建 app_data_dir 失败: {}", e), "IO_ERROR"))?;
        let db_path = app_data_dir.join("zmd.db");
        let conn = Connection::open(&db_path)
            .map_err(|e| AppError::new(format!("打开数据库失败: {}", e), "SQLITE_ERROR"))?;
        conn.execute("PRAGMA foreign_keys = ON;", [])?;
        let state = Self { conn: Mutex::new(conn) };
        state.create_tables()?;
        state.migrate_legacy_schema()?;
        state.seed_defaults()?;
        Ok(state)
    }

    /// 清理历史版本遗留的列/设置行（SQLite 3.35+ 支持 DROP COLUMN）。
    /// 新库由 create_tables 直接建出干净 schema；旧库在此处原地收敛。
    fn migrate_legacy_schema(&self) -> AppResult<()> {
        let conn = self.lock_conn()?;
        let has_column = |table: &str, column: &str| -> AppResult<bool> {
            let count: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
                params![column],
                |row| row.get(0),
            )?;
            Ok(count > 0)
        };
    for column in ["capture_offset_y", "template_ref"] {
        if has_column("region_config", column)? {
            conn.execute(&format!("ALTER TABLE region_config DROP COLUMN {column}"), [])?;
        }
    }
    if !has_column("capture_session", "screenshot_thumbnail_path")? {
        conn.execute(
            "ALTER TABLE capture_session ADD COLUMN screenshot_thumbnail_path TEXT",
            [],
        )?;
    }
    conn.execute(
        "DELETE FROM app_setting WHERE key IN ('overlap_max', 'last_aspect_ratio', \
         'calibration_target_delta_x', 'calibration_target_delta_y')",
        [],
    )?;
        Ok(())
    }

    fn create_tables(&self) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("
            CREATE TABLE IF NOT EXISTS region_config (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                category TEXT NOT NULL,
                aspect_ratio TEXT NOT NULL,
                scroll_mode TEXT NOT NULL,
                grid_rows INTEGER NOT NULL,
                grid_cols INTEGER NOT NULL,
                overlap_x REAL NOT NULL,
                overlap_y REAL NOT NULL,
                drag_x INTEGER NOT NULL,
                drag_y INTEGER NOT NULL,
                capture_region_x REAL NOT NULL DEFAULT 0.0,
                capture_region_y REAL NOT NULL DEFAULT 0.0,
                target_w INTEGER NOT NULL DEFAULT 0,
                target_h INTEGER NOT NULL DEFAULT 0,
                sub_map TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(name, aspect_ratio, scroll_mode)
            );

            CREATE TABLE IF NOT EXISTS scroll_mode (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                scroll_count INTEGER NOT NULL,
                is_default BOOLEAN NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS capture_session (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                started_at TEXT NOT NULL,
                finished_at TEXT,
                region TEXT,
                scroll_mode TEXT,
                grid_rows INTEGER,
                grid_cols INTEGER,
                total_shots INTEGER,
                status TEXT NOT NULL,
                original_path TEXT,
                exported_path TEXT,
                thumbnail_path TEXT,
                screenshot_thumbnail_path TEXT,
                crop_box TEXT,
                output_format TEXT,
                jpg_quality INTEGER
            );

            CREATE TABLE IF NOT EXISTS app_setting (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS window_state (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                x INTEGER,
                y INTEGER,
                width INTEGER,
                height INTEGER,
                is_maximized BOOLEAN DEFAULT 0,
                always_on_top BOOLEAN DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_session_started ON capture_session(started_at DESC);
        ")?;

        Ok(())
    }

    /// 首次启动写入默认数据
    fn seed_defaults(&self) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let conn = self.lock_conn()?;
        for (name, count, is_default) in SCROLL_MODES {
            conn.execute(
                "INSERT OR IGNORE INTO scroll_mode (name, scroll_count, is_default) VALUES (?, ?, ?)",
                params![name, count, is_default],
            )?;
        }
        Self::insert_default_regions(&conn, &now)?;
        for (key, value) in default_settings() {
            conn.execute(
                "INSERT OR IGNORE INTO app_setting (key, value, updated_at) VALUES (?, ?, ?)",
                params![key, value, now],
            )?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO window_state (id, width, height, is_maximized, always_on_top, updated_at) VALUES (1, 900, 600, 0, 0, ?)",
            params![now],
        )?;
        Ok(())
    }

    /// 写入默认区域配置（仅 0次 记录）
    fn insert_default_regions(conn: &Connection, now: &str) -> AppResult<()> {
        for r in default_regions() {
            if r.scroll_mode != "0次" {
                continue;
            }
            conn.execute(
                &format!(
                    "INSERT OR IGNORE INTO region_config ({}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    REGION_INSERT_FIELDS
                ),
                params![
                    r.name.as_str(), r.category.as_str(), "16:9", r.scroll_mode.as_str(),
                    r.grid_rows, r.grid_cols, r.overlap_x, r.overlap_y,
                    r.drag_x, r.drag_y, r.capture_region_x, r.capture_region_y,
                    r.target_w, r.target_h, r.sub_map.as_deref(), now, now
                ],
            )?;
            // 旧版本内置「旧水坝」target 由 8700 修正为 8600；仅迁移未被用户改动过的默认记录
            if r.name == "武陵-旧水坝" {
                conn.execute(
                    "UPDATE region_config SET grid_rows = ?, grid_cols = ?, overlap_x = ?, overlap_y = ?, \
                     drag_x = ?, drag_y = ?, target_w = ?, target_h = ?, updated_at = ? \
                     WHERE name = ? AND category = ? AND aspect_ratio = '16:9' AND scroll_mode = ? \
                     AND target_w = 8700 AND target_h = 8700",
                    params![
                        r.grid_rows, r.grid_cols, r.overlap_x, r.overlap_y,
                        r.drag_x, r.drag_y, r.target_w, r.target_h, now,
                        r.name.as_str(), r.category.as_str(), r.scroll_mode.as_str()
                    ],
                )?;
            }
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        let conn = self.lock_conn()?;
        let result: Option<String> = conn.query_row(
            "SELECT value FROM app_setting WHERE key = ?", params![key], |row| row.get(0),
        ).optional()?;
        Ok(result)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO app_setting (key, value, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now])?;
        Ok(())
    }

    pub fn get_all_settings(&self) -> AppResult<std::collections::HashMap<String, String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT key, value FROM app_setting")?;
        let mut map = std::collections::HashMap::new();
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (k, v) = row?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn list_regions(&self) -> AppResult<Vec<RegionConfig>> {
        // 基建区域对外统一返回当前设置的截取范围，避免旧库中 0次 记录的旧比例造成显示/推算漂移
        let (capture_x, capture_y) = self.capture_region_settings();
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM region_config ORDER BY category, name, scroll_mode",
            REGION_SELECT_FIELDS))?;
        let rows = stmt.query_map([], row_to_region_config)?;
        let mut list = Vec::new();
        for row in rows {
            let mut region = row?;
            if Self::uses_adjustable_capture_region(&region.category) {
                region.capture_region_x = capture_x;
                region.capture_region_y = capture_y;
            }
            list.push(region);
        }
        Ok(list)
    }

    fn get_region(&self, name: &str, aspect_ratio: &str, scroll_mode: &str) -> AppResult<Option<RegionConfig>> {
        let conn = self.lock_conn()?;
        let result = conn.query_row(
            &format!("SELECT {} FROM region_config WHERE name = ? AND aspect_ratio = ? AND scroll_mode = ?",
                REGION_SELECT_FIELDS),
            params![name, aspect_ratio, scroll_mode],
            row_to_region_config,
        ).optional()?;
        Ok(result)
    }

    /// 读取用户设置的截取范围比例（非法/缺失回退默认值，并限制在 20%~75%）
    pub fn capture_region_settings(&self) -> (f64, f64) {
        let read = |key: &str, fallback: f64| -> f64 {
            self.get_setting(key)
                .ok()
                .flatten()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map(|v| clamp_capture_region(v, fallback))
                .unwrap_or(fallback)
        };
        (
            read("capture_region_x", CAPTURE_REGION_X),
            read("capture_region_y", CAPTURE_REGION_Y),
        )
    }

    /// 基建类区域使用全局可调截取范围；大地图/自定义保持各自固定配置
    fn uses_adjustable_capture_region(category: &str) -> bool {
        category != "大地图" && category != "自定义"
    }

    /// 从 0次记录实时推导指定次数的完整 RegionConfig。
    /// 大地图/自定义/0次：直接返回数据库值；1-8次：用 0次 target + k + rate 推导。
    pub fn derive_region_from_target(
        &self,
        region_name: &str,
        aspect_ratio: &str,
        scroll_mode: &str,
    ) -> AppResult<Option<RegionConfig>> {
        let region0 = match self.get_region(region_name, aspect_ratio, "0次")? {
            Some(r) => r,
            None => return Ok(None),
        };
        if !Self::uses_adjustable_capture_region(&region0.category) {
            if let Some(r) = self.get_region(region_name, aspect_ratio, scroll_mode)? {
                return Ok(Some(r));
            }
            return Ok(Some(region0));
        }
        let (capture_x, capture_y) = self.capture_region_settings();
        let (target_w_0, target_h_0) = if region0.target_w > 0 && region0.target_h > 0 {
            (region0.target_w, region0.target_h)
        } else {
            let img_w = (1920_f64 * capture_x).round() as i32;
            let img_h = (1080_f64 * capture_y).round() as i32;
            let ovlp_px_x = (img_w as f64 * region0.overlap_x) as i32;
            let ovlp_px_y = (img_h as f64 * region0.overlap_y) as i32;
            let step_x = img_w - ovlp_px_x;
            let step_y = img_h - ovlp_px_y;
            (step_x * region0.grid_cols + ovlp_px_x, step_y * region0.grid_rows + ovlp_px_y)
        };
        if target_w_0 <= 0 || target_h_0 <= 0 {
            return Ok(Some(region0));
        }
        let overlap_min = self.get_setting("overlap_min")?
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        let count = crate::models::scroll_mode::parse_scroll_count(scroll_mode)
            .ok_or_else(|| AppError::new(
                format!("无效的 scroll_mode: {}", scroll_mode),
                "INVALID_SCROLL_MODE",
            ))?;
        let all_counts = crate::models::scroll_mode::derive_all_counts_from_target(
            1920, 1080, target_w_0, target_h_0, overlap_min,
            capture_x, capture_y,
        );
        let derived = match all_counts {
            Some(r) => match r.counts.get(count as usize) {
                Some(d) => *d,
                None => return Ok(Some(region0)),
            },
            None => return Ok(Some(region0)),
        };

        Ok(Some(RegionConfig {
            id: region0.id, name: region0.name.clone(),
            category: region0.category.clone(), aspect_ratio: region0.aspect_ratio.clone(),
            scroll_mode: scroll_mode.to_string(),
            grid_rows: derived.actual_rows, grid_cols: derived.actual_cols,
            overlap_x: derived.overlap_x, overlap_y: derived.overlap_y,
            drag_x: derived.drag_x, drag_y: derived.drag_y,
            capture_region_x: capture_x, capture_region_y: capture_y,
            target_w: target_w_0, target_h: target_h_0, sub_map: region0.sub_map.clone(),
            created_at: region0.created_at.clone(), updated_at: region0.updated_at.clone(),
        }))
    }

    pub fn upsert_region(&self, config: &RegionConfig) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        // 基建区域统一写入当前设置的截取范围，保证落库的 0次 数据与推导一致
        let (stored_capture_x, stored_capture_y) =
            if Self::uses_adjustable_capture_region(&config.category) {
                self.capture_region_settings()
            } else {
                (config.capture_region_x, config.capture_region_y)
            };
        let conn = self.lock_conn()?;
        conn.execute(
            &format!(
                "INSERT INTO region_config ({})
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(name, aspect_ratio, scroll_mode) DO UPDATE SET
                    category = excluded.category,
                    grid_rows = excluded.grid_rows,
                    grid_cols = excluded.grid_cols,
                    overlap_x = excluded.overlap_x,
                    overlap_y = excluded.overlap_y,
                    drag_x = excluded.drag_x,
                    drag_y = excluded.drag_y,
                    capture_region_x = excluded.capture_region_x,
                    capture_region_y = excluded.capture_region_y,
                    target_w = excluded.target_w,
                    target_h = excluded.target_h,
                    sub_map = excluded.sub_map,
                    updated_at = excluded.updated_at",
                REGION_INSERT_FIELDS
            ),
            params![config.name, config.category, config.aspect_ratio, config.scroll_mode,
                config.grid_rows, config.grid_cols, config.overlap_x, config.overlap_y,
                config.drag_x, config.drag_y,
                stored_capture_x, stored_capture_y,
                config.target_w, config.target_h,
                config.sub_map, now, now],
        )?;
        Ok(())
    }

    pub fn delete_region(&self, name: &str, aspect_ratio: &str, scroll_mode: &str) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM region_config WHERE name = ? AND aspect_ratio = ? AND scroll_mode = ?",
            params![name, aspect_ratio, scroll_mode])?;
        Ok(())
    }

    pub fn list_scroll_modes(&self) -> AppResult<Vec<ScrollMode>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT id, name, scroll_count, is_default FROM scroll_mode ORDER BY id")?;
        let rows = stmt.query_map([], |row| Ok(ScrollMode {
            id: Some(row.get(0)?), name: row.get(1)?,
            scroll_count: row.get(2)?, is_default: row.get(3)?,
        }))?;
        let mut list = Vec::new();
        for row in rows { list.push(row?); }
        Ok(list)
    }

    pub fn load_window_state(&self) -> AppResult<WindowState> {
        let conn = self.lock_conn()?;
        let result = conn.query_row(
            "SELECT x, y, width, height, is_maximized, always_on_top, updated_at FROM window_state WHERE id = 1",
            [], |row| Ok(WindowState {
                x: row.get(0)?, y: row.get(1)?, width: row.get(2)?, height: row.get(3)?,
                is_maximized: row.get(4)?, always_on_top: row.get(5)?, updated_at: row.get(6)?,
            }),
        ).optional()?;
        Ok(result.unwrap_or_default())
    }

    pub fn save_window_state(&self, state: &WindowState) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO window_state (id, x, y, width, height, is_maximized, always_on_top, updated_at)
             VALUES (1, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                x = excluded.x, y = excluded.y, width = excluded.width, height = excluded.height,
                is_maximized = excluded.is_maximized, always_on_top = excluded.always_on_top,
                updated_at = excluded.updated_at",
            params![state.x, state.y, state.width, state.height, state.is_maximized, state.always_on_top, now],
        )?;
        Ok(())
    }

    pub fn insert_session(&self, session: &CaptureSession) -> AppResult<i64> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO capture_session (started_at, finished_at, region, scroll_mode, grid_rows, grid_cols, total_shots, status, original_path, exported_path, thumbnail_path, screenshot_thumbnail_path, crop_box, output_format, jpg_quality)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![session.started_at, session.finished_at, session.region, session.scroll_mode,
                session.grid_rows, session.grid_cols, session.total_shots, session.status,
                session.original_path, session.exported_path, session.thumbnail_path,
                session.screenshot_thumbnail_path, session.crop_box, session.output_format, session.jpg_quality],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_session(&self, id: i64, session: &CaptureSession) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE capture_session SET finished_at = ?, status = ?, original_path = ?, exported_path = ?, thumbnail_path = ?, screenshot_thumbnail_path = ?, crop_box = ?, output_format = ?, jpg_quality = ?, total_shots = ? WHERE id = ?",
            params![session.finished_at, session.status, session.original_path, session.exported_path,
                session.thumbnail_path, session.screenshot_thumbnail_path, session.crop_box,
                session.output_format, session.jpg_quality, session.total_shots, id],
        )?;
        Ok(())
    }

    pub fn update_session_paths(&self, session_id: i64, original_path: Option<&str>,
        exported_path: Option<&str>, screenshot_thumbnail_path: Option<&str>, crop_box: Option<&str>) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let conn = self.lock_conn()?;
        // exported_path / screenshot_thumbnail_path 均追加（换行分隔），支持一次会话保存多张裁剪图
        conn.execute(
            "UPDATE capture_session SET
                original_path = COALESCE(?, original_path),
                exported_path = CASE
                    WHEN ? IS NULL THEN exported_path
                    WHEN exported_path IS NULL OR exported_path = '' THEN ?
                    ELSE exported_path || char(10) || ?
                END,
                screenshot_thumbnail_path = CASE
                    WHEN ? IS NULL THEN screenshot_thumbnail_path
                    WHEN screenshot_thumbnail_path IS NULL OR screenshot_thumbnail_path = '' THEN ?
                    ELSE screenshot_thumbnail_path || char(10) || ?
                END,
                crop_box = COALESCE(?, crop_box),
                finished_at = COALESCE(finished_at, ?)
             WHERE id = ?",
            params![original_path,
                exported_path, exported_path, exported_path,
                screenshot_thumbnail_path, screenshot_thumbnail_path, screenshot_thumbnail_path,
                crop_box, now, session_id],
        )?;
        Ok(())
    }

    /// 覆盖写入 session 的截图路径与截图缩略图路径（用于删除单张截图后的回写）
    pub fn set_session_exported_paths(&self, session_id: i64, exported_path: Option<String>, screenshot_thumbnail_path: Option<String>) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE capture_session SET exported_path = ?, screenshot_thumbnail_path = ? WHERE id = ?",
            params![exported_path, screenshot_thumbnail_path, session_id],
        )?;
        Ok(())
    }

    pub fn list_sessions(&self) -> AppResult<Vec<CaptureSession>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("
            SELECT id, started_at, finished_at, region, scroll_mode, grid_rows, grid_cols,
                   total_shots, status, original_path, exported_path, thumbnail_path,
                   screenshot_thumbnail_path, crop_box, output_format, jpg_quality
            FROM capture_session ORDER BY started_at DESC
        ")?;
        let rows = stmt.query_map([], row_to_session)?;
        let mut list = Vec::new();
        for row in rows { list.push(row?); }
        Ok(list)
    }

    pub fn get_session(&self, session_id: i64) -> AppResult<Option<CaptureSession>> {
        let conn = self.lock_conn()?;
        let session = conn.query_row(
            "SELECT id, started_at, finished_at, region, scroll_mode, grid_rows, grid_cols,
                    total_shots, status, original_path, exported_path, thumbnail_path,
                    screenshot_thumbnail_path, crop_box, output_format, jpg_quality
             FROM capture_session WHERE id = ?",
            params![session_id], row_to_session,
        ).optional()?;
        Ok(session)
    }

    pub fn delete_session(&self, session_id: i64) -> AppResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM capture_session WHERE id = ?", params![session_id])?;
        Ok(())
    }

    /// 重置所有数据：region_config/app_setting/window_state 恢复默认值；
    /// include_history=true 时同时清空 capture_session 并删除其关联的磁盘文件
    /// （原图 / 截图 / 缩略图一并清理，缩略图始终随记录清理）。
    pub fn reset_data(&self, include_history: bool) -> AppResult<()> {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

        // 先收集待删除的磁盘文件路径（清历史时用），随后再执行数据库重置
        let files_to_delete = if include_history {
            let conn = self.lock_conn()?;
            let mut files = Vec::new();
            let mut stmt = conn.prepare(
                "SELECT original_path, exported_path, thumbnail_path, screenshot_thumbnail_path FROM capture_session",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            for row in rows {
                let (original, exported, thumbnail, screenshot_thumbnail) = row?;
                for p in [original, thumbnail].into_iter().flatten() {
                    if !p.is_empty() {
                        files.push(p);
                    }
                }
                for multi in [exported, screenshot_thumbnail].into_iter().flatten() {
                    for line in multi.lines() {
                        let line = line.trim();
                        if !line.is_empty() {
                            files.push(line.to_string());
                        }
                    }
                }
            }
            files
        } else {
            Vec::new()
        };

        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM region_config", [])?;
        Self::insert_default_regions(&conn, &now)?;
        conn.execute("DELETE FROM app_setting", [])?;
        for (key, value) in default_settings() {
            conn.execute(
                "INSERT OR IGNORE INTO app_setting (key, value, updated_at) VALUES (?, ?, ?)",
                params![key, value, now])?;
        }
        conn.execute("DELETE FROM window_state", [])?;
        conn.execute(
            "INSERT INTO window_state (id, width, height, is_maximized, always_on_top, updated_at) VALUES (1, 900, 600, 0, 0, ?)",
            params![now])?;
        if include_history {
            conn.execute("DELETE FROM capture_session", [])?;
        }
        drop(conn);

        // 数据库已清空，再删除磁盘文件（失败不影响重置流程）
        for path in files_to_delete {
            let _ = std::fs::remove_file(path);
        }

        Ok(())
    }
}
