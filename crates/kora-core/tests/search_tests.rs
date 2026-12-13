use std::thread;

use kora_core::{
    build_fts_query, create_note, hybrid_search, open_db, Connection, KoraPaths,
    LocalBilingualEmbedder, NoteInput, SearchMode, SearchQuery,
};
use tempfile::TempDir;

struct Env {
    conn: Connection,
    paths: KoraPaths,
    _dir: TempDir,
}

fn env() -> Env {
    let dir = TempDir::new().expect("tempdir");
    let paths = KoraPaths::resolve(Some(dir.path())).expect("paths");
    let conn = open_db(&paths).expect("open");
    Env {
        conn,
        paths,
        _dir: dir,
    }
}

fn add(env: &Env, embedder: &LocalBilingualEmbedder, title: &str, body: &str, space: &str) {
    create_note(
        &env.conn,
        &env.paths,
        embedder,
        &NoteInput {
            title: title.to_string(),
            body: body.to_string(),
            space: space.to_string(),
            tags: Vec::new(),
            source: "human".to_string(),
        },
    )
    .unwrap();
}

fn titles(hits: &[kora_core::SearchHit]) -> Vec<&str> {
    hits.iter().map(|hit| hit.title.as_str()).collect()
}

fn pos(hits: &[kora_core::SearchHit], title: &str) -> usize {
    titles(hits)
        .iter()
        .position(|item| *item == title)
        .unwrap_or_else(|| panic!("missing {title} in {:?}", titles(hits)))
}

#[test]
fn bilingual_queries_and_fts_specials_do_not_error() {
    let env = env();
    let embedder = LocalBilingualEmbedder;
    add(&env, &embedder, "MEC Offload", "task offload", "general");
    add(
        &env,
        &embedder,
        "三维轨迹",
        "本文讨论三维轨迹规划与控制。",
        "general",
    );
    add(
        &env,
        &embedder,
        "Cooking",
        "Boil pasta in salted water and serve warm.",
        "general",
    );
    add(
        &env,
        &embedder,
        "SQLite混合",
        "使用 sqlite-vec 完成混合检索，结合 BM25 与向量。",
        "general",
    );
    add(
        &env,
        &embedder,
        "GRPO笔记",
        "GRPO 微调可以提升小模型的推理能力。",
        "general",
    );
    add(
        &env,
        &embedder,
        "无人机MAPPO",
        "无人机轨迹优化采用 MAPPO 算法进行多机协同。",
        "general",
    );
    add(
        &env,
        &embedder,
        "Space Specific",
        "only in this space about multi-uav MEC",
        "uav-mec-rl",
    );
    add(
        &env,
        &embedder,
        "Repeat",
        "alpha alpha alpha alpha alpha signal",
        "general",
    );
    add(
        &env,
        &embedder,
        "Once",
        "alpha signal appears once",
        "general",
    );
    add(
        &env,
        &embedder,
        "Dedup Target",
        "# One\n\nmappodedup lives in the first section.\n\n# Two\n\nmappodedup lives in the second section.\n",
        "general",
    );

    let special = build_fts_query("C++ (v2): *foo-bar*");
    assert!(!special.contains('*'));
    assert!(!special.contains('('));
    let mut weird = SearchQuery::new("C++ (v2): *foo-bar*");
    weird.limit = 5;
    assert!(hybrid_search(&env.conn, &embedder, &weird).is_ok());
    let mut emptyish = SearchQuery::new("***((()))");
    emptyish.limit = 5;
    assert!(hybrid_search(&env.conn, &embedder, &emptyish).is_ok());

    let mut mappo = SearchQuery::new("无人机轨迹优化 MAPPO");
    mappo.limit = 5;
    let mappo_hits = hybrid_search(&env.conn, &embedder, &mappo).unwrap();
    assert_eq!(
        mappo_hits.first().map(|hit| hit.title.as_str()),
        Some("无人机MAPPO")
    );
    assert!(mappo_hits
        .iter()
        .all(|hit| hit.snippet.chars().count() <= 220));

    let mut sqlite = SearchQuery::new("sqlite-vec 混合检索");
    sqlite.limit = 5;
    let sqlite_hits = hybrid_search(&env.conn, &embedder, &sqlite).unwrap();
    assert_eq!(
        sqlite_hits.first().map(|hit| hit.title.as_str()),
        Some("SQLite混合")
    );

    let mut sqlite_part = SearchQuery::new("sqlite");
    sqlite_part.mode = SearchMode::Bm25;
    sqlite_part.limit = 5;
    let part_hits = hybrid_search(&env.conn, &embedder, &sqlite_part).unwrap();
    assert!(part_hits.iter().any(|hit| hit.title == "SQLite混合"));

    let mut grpo = SearchQuery::new("GRPO 微调");
    grpo.limit = 5;
    let grpo_hits = hybrid_search(&env.conn, &embedder, &grpo).unwrap();
    assert_eq!(
        grpo_hits.first().map(|hit| hit.title.as_str()),
        Some("GRPO笔记")
    );

    let mut alpha = SearchQuery::new("alpha");
    alpha.mode = SearchMode::Bm25;
    alpha.limit = 10;
    let alpha_hits = hybrid_search(&env.conn, &embedder, &alpha).unwrap();
    assert!(pos(&alpha_hits, "Repeat") < pos(&alpha_hits, "Once"));

    let mut morph = SearchQuery::new("offloading trajectory");
    morph.limit = 20;
    let hybrid_hits = hybrid_search(&env.conn, &embedder, &morph).unwrap();
    assert!(
        hybrid_hits.iter().any(|hit| hit.title == "MEC Offload"),
        "hybrid={:?}",
        titles(&hybrid_hits)
    );
    let offload = hybrid_hits
        .iter()
        .find(|hit| hit.title == "MEC Offload")
        .unwrap();
    assert!(offload.vector_rank.is_some());
    assert!(offload.bm25_rank.is_none());
    assert!(offload.score > 0.0);
    assert!(pos(&hybrid_hits, "MEC Offload") < pos(&hybrid_hits, "Cooking"));
    morph.mode = SearchMode::Bm25;
    let bm25_hits = hybrid_search(&env.conn, &embedder, &morph).unwrap();
    assert!(
        bm25_hits.iter().all(|hit| hit.title != "MEC Offload"),
        "bm25={:?}",
        titles(&bm25_hits)
    );
    morph.mode = SearchMode::Vector;
    let vector_hits = hybrid_search(&env.conn, &embedder, &morph).unwrap();
    assert!(vector_hits.iter().any(|hit| hit.title == "MEC Offload"));

    let mut space = SearchQuery::new("multi-uav");
    space.space = Some("uav-mec-rl".to_string());
    space.limit = 10;
    let space_hits = hybrid_search(&env.conn, &embedder, &space).unwrap();
    assert!(space_hits.iter().any(|hit| hit.title == "Space Specific"));
    assert!(space_hits.iter().all(|hit| hit.space == "uav-mec-rl"));

    let mut dedup = SearchQuery::new("mappodedup");
    dedup.limit = 10;
    dedup.dedup_by_doc = true;
    let deduped = hybrid_search(&env.conn, &embedder, &dedup).unwrap();
    assert_eq!(
        deduped
            .iter()
            .filter(|hit| hit.title == "Dedup Target")
            .count(),
        1
    );
    dedup.dedup_by_doc = false;
    let multi = hybrid_search(&env.conn, &embedder, &dedup).unwrap();
    assert!(
        multi
            .iter()
            .filter(|hit| hit.title == "Dedup Target")
            .count()
            >= 2,
        "chunks={:?}",
        titles(&multi)
    );
}

#[test]
fn concurrent_wal_writers_and_searchers() {
    let dir = TempDir::new().unwrap();
    {
        let paths = KoraPaths::resolve(Some(dir.path())).unwrap();
        let conn = open_db(&paths).unwrap();
        drop(conn);
    }
    let root = dir.path();
    thread::scope(|scope| {
        for worker in 0..8 {
            scope.spawn(move || {
                let paths = KoraPaths::resolve(Some(root)).unwrap();
                let conn = open_db(&paths).unwrap();
                let embedder = LocalBilingualEmbedder;
                for index in 0..4 {
                    create_note(
                        &conn,
                        &paths,
                        &embedder,
                        &NoteInput {
                            title: format!("worker-{worker}-{index}"),
                            body: format!("sqlite-vec 无人机 note {worker}-{index}"),
                            space: "general".to_string(),
                            tags: Vec::new(),
                            source: "human".to_string(),
                        },
                    )
                    .expect("create");
                }
                let mut special = SearchQuery::new("C++ (v2): *foo-bar*");
                special.limit = 5;
                hybrid_search(&conn, &embedder, &special).expect("special search");
                let mut query = SearchQuery::new("sqlite-vec 无人机");
                query.limit = 5;
                let hits = hybrid_search(&conn, &embedder, &query).expect("search");
                assert!(!hits.is_empty());
            });
        }
    });
    let paths = KoraPaths::resolve(Some(dir.path())).unwrap();
    let conn = open_db(&paths).unwrap();
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))
        .unwrap();
    assert_eq!(total, 32);
}
