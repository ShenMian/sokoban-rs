use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    str::FromStr,
};

use rusqlite::{Connection, OptionalExtension};
use soukoban::prelude::*;

#[derive(Clone, Copy)]
pub enum BestMetric {
    Move,
    Push,
}

pub struct Database {
    connection: Connection,
}

impl Database {
    /// Creates a new Database instance with a connection to a file-based database.
    pub fn from_file<P: AsRef<Path>>(path: P) -> Self {
        Self {
            connection: Connection::open(path).expect("failed to open database"),
        }
    }

    /// Creates a new Database instance with an in-memory connection.
    #[cfg_attr(not(test), expect(dead_code))]
    pub fn from_memory() -> Self {
        Self {
            connection: Connection::open_in_memory().expect("failed to open database"),
        }
    }

    /// Initializes the database by creating the necessary tables.
    pub fn initialize(&self) {
        const CREATE_LEVEL_TABLE: &str = "
            CREATE TABLE IF NOT EXISTS tb_level (
                id       INTEGER PRIMARY KEY AUTOINCREMENT,
                title    TEXT,
                author   TEXT,
                comments TEXT,
                map      TEXT NOT NULL,
                width    INTEGER NOT NULL CHECK(width > 0),
                height   INTEGER NOT NULL CHECK(height > 0),
                hash     INTEGER NOT NULL UNIQUE,
                datetime DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
            )
        ";
        const CREATE_LEVEL_INDICES: &str =
            "CREATE UNIQUE INDEX IF NOT EXISTS ux_level_hash ON tb_level(hash)";
        const CREATE_SNAPSHOT_TABLE: &str = "
            CREATE TABLE IF NOT EXISTS tb_snapshot (
                level_id  INTEGER,
                actions   TEXT,
                datetime  DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                best_move BOOLEAN NOT NULL DEFAULT 0 CHECK (best_move IN (0, 1)),
                best_push BOOLEAN NOT NULL DEFAULT 0 CHECK (best_push IN (0, 1)),
                PRIMARY KEY (level_id, best_move, best_push),
                FOREIGN KEY (level_id) REFERENCES tb_level(id) ON DELETE CASCADE
            )
        ";

        self.connection.execute(CREATE_LEVEL_TABLE, ()).unwrap();
        self.connection.execute(CREATE_LEVEL_INDICES, ()).unwrap();
        self.connection.execute(CREATE_SNAPSHOT_TABLE, ()).unwrap();
    }

    /// Imports multiple levels into the database.
    pub fn import_levels(&self, levels: &[Level]) {
        let transaction = self.connection.unchecked_transaction().unwrap();
        for level in levels {
            self.import_level(level);
        }
        transaction.commit().unwrap();
    }

    /// Imports a single level into the database.
    pub fn import_level(&self, level: &Level) {
        let title = level.metadata().get("title");
        let author = level.metadata().get("author");
        let comments = level.metadata().get("comments");
        let hash = Database::normalized_hash(level);

        let _ = self.connection.execute(
            "INSERT INTO tb_level(title, author, comments, map, width, height, hash) VALUES (?, ?, ?, ?, ?, ?, ?)",
            (title, author, comments, level.map().to_string(), level.map().dimensions().x, level.map().dimensions().y, hash),
        );
    }

    /// Returns the level ID by the provided level.
    pub fn get_level_id(&self, level: &Level) -> Option<u64> {
        let hash = Self::normalized_hash(level);
        self.query_optional("SELECT id FROM tb_level WHERE hash = ?", [hash], |row| {
            row.get::<_, i64>(0)
        })
        .map(|id| id as u64)
    }

    /// Returns a level based by ID.
    pub fn get_level_by_id(&self, id: u64) -> Option<Level> {
        let mut statement = self
            .connection
            .prepare("SELECT map, title, author, comments FROM tb_level WHERE id = ?")
            .unwrap();
        let mut rows = statement.query([id as i64]).unwrap();
        let row = rows.next().unwrap()?;

        let map = row.get::<_, String>(0).unwrap();
        let mut metadata = String::new();
        if let Ok(title) = row.get::<_, String>(1) {
            metadata.push_str(&format!("title: {title}\n"));
        }
        if let Ok(author) = row.get::<_, String>(2) {
            metadata.push_str(&format!("author: {author}\n"));
        }
        if let Ok(comments) = row.get::<_, String>(3) {
            metadata.push_str(&format!("comment:\n{comments}\ncomment-end:\n"));
        }
        let level = Level::from_str(&(map + &metadata)).unwrap();
        Some(level)
    }

    /// Returns the ID of the next unsolved level after the provided ID.
    pub fn next_unsolved_level_id(&self, id: u64) -> Option<u64> {
        self.query_optional(
            "SELECT id FROM tb_level WHERE id > ? AND id NOT IN (SELECT DISTINCT level_id FROM tb_snapshot) ORDER BY id ASC LIMIT 1",
            [id as i64],
            |row| row.get::<_, i64>(0),
        )
        .map(|id| id as u64)
    }

    /// Returns the ID of the previous unsolved level before the provided ID.
    pub fn previous_unsolved_level_id(&self, id: u64) -> Option<u64> {
        self.query_optional(
            "SELECT id FROM tb_level WHERE id < ? AND id NOT IN (SELECT DISTINCT level_id FROM tb_snapshot) ORDER BY id DESC LIMIT 1",
            [id as i64],
            |row| row.get::<_, i64>(0),
        )
        .map(|id| id as u64)
    }

    /// Returns the best solution for the given metric.
    pub fn best_solution(&self, level_id: u64, metric: BestMetric) -> Option<Actions> {
        const MOVE_SQL: &str =
            "SELECT actions FROM tb_snapshot WHERE level_id = ? AND best_move = 1";
        const PUSH_SQL: &str =
            "SELECT actions FROM tb_snapshot WHERE level_id = ? AND best_push = 1";
        let sql = match metric {
            BestMetric::Move => MOVE_SQL,
            BestMetric::Push => PUSH_SQL,
        };
        self.query_optional(sql, [level_id as i64], |row| row.get::<_, String>(0))
            .map(|lurd| Actions::from_str(&lurd).unwrap())
    }

    pub fn update_solution(&self, level_id: u64, solution: &Actions) {
        self.update_best(level_id, solution, BestMetric::Move);
        self.update_best(level_id, solution, BestMetric::Push);
    }

    fn update_best(&self, level_id: u64, solution: &Actions, metric: BestMetric) {
        const UPDATE_MOVE: &str =
            "UPDATE tb_snapshot SET actions = ? WHERE level_id = ? AND best_move = 1";
        const UPDATE_PUSH: &str =
            "UPDATE tb_snapshot SET actions = ? WHERE level_id = ? AND best_push = 1";
        const INSERT_MOVE: &str =
            "INSERT INTO tb_snapshot (level_id, actions, best_move) VALUES (?, ?, 1)";
        const INSERT_PUSH: &str =
            "INSERT INTO tb_snapshot (level_id, actions, best_push) VALUES (?, ?, 1)";

        let (value, update_sql, insert_sql) = match metric {
            BestMetric::Move => (solution.moves(), UPDATE_MOVE, INSERT_MOVE),
            BestMetric::Push => (solution.shifts(), UPDATE_PUSH, INSERT_PUSH),
        };
        let best_value = self
            .best_solution(level_id, metric)
            .map(|best| match metric {
                BestMetric::Move => best.moves(),
                BestMetric::Push => best.shifts(),
            });
        let lurd = solution.to_string();

        match best_value {
            Some(best_value) if value < best_value => {
                self.connection
                    .execute(update_sql, (lurd, level_id as i64))
                    .unwrap();
            }
            None => {
                self.connection
                    .execute(insert_sql, (level_id as i64, lurd))
                    .unwrap();
            }
            _ => {}
        }
    }

    /// Returns the maximum level ID.
    pub fn max_level_id(&self) -> Option<u64> {
        self.connection
            .query_row("SELECT MAX(id) FROM tb_level", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .ok()
            .flatten()
            .map(|id| id as u64)
    }

    /// Returns the minimum level ID.
    pub fn min_level_id(&self) -> Option<u64> {
        self.connection
            .query_row("SELECT MIN(id) FROM tb_level", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .ok()
            .flatten()
            .map(|id| id as u64)
    }

    fn query_optional<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        map: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    ) -> Option<T> {
        self.connection
            .query_row(sql, params, map)
            .optional()
            .ok()
            .flatten()
    }

    /// Computes a normalized hash for the provided level.
    fn normalized_hash(level: &Level) -> String {
        let mut hasher = DefaultHasher::new();
        let mut map = level.map().clone();
        map.canonicalize();
        map.hash(&mut hasher);
        let hash = hasher.finish();
        // Must convert the hash to a string first, otherwise rusqlite may throw an error.
        hash.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: &str =
        "#####\n#@$.#\n#####\n\n######\n#@$ .#\n######\n\n#######\n#@ $ .#\n#######";

    fn database() -> Database {
        let database = Database::from_memory();
        database.initialize();
        database
    }

    fn level(index: usize) -> Level {
        Level::load_nth_from_str(LEVELS, index).unwrap()
    }

    #[test]
    fn deduplicates_imported_levels() {
        let database = database();
        let first = level(0);

        database.import_levels(&[first.clone(), first.clone()]);
        database.import_levels(&[level(1), level(2)]);

        assert_eq!(database.min_level_id(), Some(1));
        assert_eq!(database.max_level_id(), Some(3));
        assert_eq!(database.get_level_id(&first), Some(1));

        let fetched = database.get_level_by_id(1).unwrap();
        assert_eq!(fetched.map().to_string(), first.map().to_string());
        assert_eq!(database.get_level_id(&fetched), Some(1));
    }

    #[test]
    fn keeps_best_move_and_best_push_solutions() {
        let database = database();
        database.import_levels(&[level(0)]);
        let id = database.get_level_id(&level(0)).unwrap();

        let solution = Actions::from_str("llllLL").unwrap();
        database.update_solution(id, &solution);
        assert_eq!(
            database
                .best_solution(id, BestMetric::Move)
                .unwrap()
                .to_string(),
            "llllLL"
        );
        assert_eq!(
            database
                .best_solution(id, BestMetric::Push)
                .unwrap()
                .to_string(),
            "llllLL"
        );

        // Fewer moves, more pushes: only the move record improves.
        let solution = Actions::from_str("LLL").unwrap();
        database.update_solution(id, &solution);
        assert_eq!(
            database
                .best_solution(id, BestMetric::Move)
                .unwrap()
                .to_string(),
            "LLL"
        );
        assert_eq!(
            database
                .best_solution(id, BestMetric::Push)
                .unwrap()
                .to_string(),
            "llllLL"
        );

        // Fewer pushes, more moves: only the push record improves.
        let solution = Actions::from_str("llll").unwrap();
        database.update_solution(id, &solution);
        assert_eq!(
            database
                .best_solution(id, BestMetric::Move)
                .unwrap()
                .to_string(),
            "LLL"
        );
        assert_eq!(
            database
                .best_solution(id, BestMetric::Push)
                .unwrap()
                .to_string(),
            "llll"
        );

        // Worse on both metrics: nothing changes.
        let solution = Actions::from_str("lllllLL").unwrap();
        database.update_solution(id, &solution);
        assert_eq!(
            database
                .best_solution(id, BestMetric::Move)
                .unwrap()
                .to_string(),
            "LLL"
        );
        assert_eq!(
            database
                .best_solution(id, BestMetric::Push)
                .unwrap()
                .to_string(),
            "llll"
        );
    }

    #[test]
    fn navigates_to_unsolved_levels() {
        let database = database();
        database.import_levels(&[level(0), level(1), level(2)]);
        let ids: Vec<u64> = (0..3)
            .map(|index| database.get_level_id(&level(index)).unwrap())
            .collect();
        assert_eq!(ids, [1, 2, 3]);

        assert_eq!(database.next_unsolved_level_id(1), Some(2));
        assert_eq!(database.previous_unsolved_level_id(3), Some(2));
        assert_eq!(database.next_unsolved_level_id(3), None);
        assert_eq!(database.previous_unsolved_level_id(1), None);

        database.update_solution(2, &Actions::from_str("ll").unwrap());
        assert_eq!(database.next_unsolved_level_id(1), Some(3));
        assert_eq!(database.previous_unsolved_level_id(3), Some(1));
        assert_eq!(database.next_unsolved_level_id(2), Some(3));
    }
}
