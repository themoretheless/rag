use super::*;
use crate::db::lin_engine::LinWriter;
use crate::models::Chunk;
use crate::models::Document;
use chrono::Utc;

fn sample_hit(chunk_id: &str, doc_id: &str, score: f32) -> SearchHit {
    SearchHit {
        chunk_id: chunk_id.into(),
        document_id: doc_id.into(),
        document_title: format!("title-{doc_id}"),
        document_uri: format!("uri://{doc_id}"),
        chunk_index: 0,
        content: format!("content of {chunk_id}"),
        score,
        score_vec: Some(score),
        score_lex: None,
        score_rrf: None,
        score_rerank: None,
        snippet: None,
        char_start: Some(0),
        char_end: Some(10),
        heading_path: None,
        section: None,
        context: None,
        explanation: None,
        rank_vec: None,
        rank_lex: None,
    }
}

fn hit_from_chunk(chunk: &Chunk, score: f32, title: &str, uri: &str) -> SearchHit {
    SearchHit {
        chunk_id: chunk.id.clone(),
        document_id: chunk.document_id.clone(),
        document_title: title.to_string(),
        document_uri: uri.to_string(),
        chunk_index: chunk.chunk_index,
        content: chunk.content.clone(),
        score,
        score_vec: Some(score),
        char_start: Some(chunk.char_start),
        char_end: Some(chunk.char_end),
        ..Default::default()
    }
}

#[test]
fn ranking_order_matches_cosine() {
    let q = [1.0f32, 0.0, 0.0];
    let a = [1.0f32, 0.0, 0.0];
    let b = [0.0f32, 1.0, 0.0];
    let c = [-1.0f32, 0.0, 0.0];

    let mut scores = [
        (cosine_similarity(&q, &b), "b"),
        (cosine_similarity(&q, &c), "c"),
        (cosine_similarity(&q, &a), "a"),
    ];
    scores.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap_or(std::cmp::Ordering::Equal));

    assert_eq!(scores[0].1, "a");
    assert_eq!(scores[1].1, "b");
    assert_eq!(scores[2].1, "c");
    assert!((scores[0].0 - 1.0).abs() < 1e-5);
}

#[test]
fn search_hit_fields_populated() {
    let chunk = Chunk {
        id: "c1".into(),
        document_id: "d1".into(),
        chunk_index: 2,
        content: "hello".into(),
        embedding: vec![1.0, 0.0],
        char_start: 0,
        char_end: 5,
        metadata_json: "{}".into(),
    };
    let hit = hit_from_chunk(&chunk, 0.9, "Title", "uri://x");
    assert_eq!(hit.chunk_id, "c1");
    assert_eq!(hit.document_title, "Title");
    assert_eq!(hit.chunk_index, 2);
    assert!((hit.score - 0.9).abs() < 1e-6);
}

#[test]
fn rrf_prefers_items_high_in_both_lists() {
    // a ranks 1 in both lists → highest RRF
    // b ranks 1 vec / 3 lex
    // c ranks 2 vec / 2 lex
    let vec_list = vec![
        sample_hit("a", "d1", 0.9),
        sample_hit("c", "d2", 0.8),
        sample_hit("b", "d3", 0.7),
    ];
    let mut lex_a = sample_hit("a", "d1", 5.0);
    lex_a.score_vec = None;
    lex_a.score_lex = Some(5.0);
    let mut lex_c = sample_hit("c", "d2", 4.0);
    lex_c.score_vec = None;
    lex_c.score_lex = Some(4.0);
    let mut lex_b = sample_hit("b", "d3", 3.0);
    lex_b.score_vec = None;
    lex_b.score_lex = Some(3.0);
    let lex_list = vec![lex_a, lex_c, lex_b];

    let fused = fuse_rrf(&vec_list, &lex_list, 60.0);
    assert_eq!(fused[0].chunk_id, "a");
    assert!(fused[0].score_rrf.is_some());
    assert!(fused[0].score_vec.is_some());
    assert!(fused[0].score_lex.is_some());
    // RRF(a) = 1/(60+1) + 1/(60+1)
    let expected_a = 2.0 / 61.0;
    assert!((fused[0].score_rrf.unwrap() - expected_a).abs() < 1e-6);
    assert!((fused[0].score - expected_a).abs() < 1e-6);
}

#[test]
fn rrf_ties_order_by_document_identity_not_random_chunk_id() {
    // Chunk ids are random UUIDs per ingest, so a tie-break on them shuffles
    // equal-RRF hits between runs. Ties must resolve by stable document identity.
    let vec_list = vec![sample_hit("zzz", "doc-a", 0.9)];
    let lex_list = vec![sample_hit("aaa", "doc-b", 5.0)];
    let fused = fuse_rrf(&vec_list, &lex_list, 60.0);
    assert_eq!(fused.len(), 2);
    assert!((fused[0].score - fused[1].score).abs() < 1e-9);
    assert_eq!(fused[0].document_id, "doc-a");
    assert_eq!(fused[1].document_id, "doc-b");
}

#[test]
fn rrf_ties_order_by_uri_before_random_document_id() {
    // Fresh ingests assign random document UUIDs too; only the uri is stable
    // across runs, so it must win the tie-break over document_id.
    let mut later_doc = sample_hit("zzz", "doc-a", 0.9);
    later_doc.document_uri = "file://z-last.md".into();
    let mut earlier_doc = sample_hit("aaa", "doc-z", 5.0);
    earlier_doc.document_uri = "file://a-first.md".into();
    let fused = fuse_rrf(&[later_doc], &[earlier_doc], 60.0);
    assert_eq!(fused.len(), 2);
    assert!((fused[0].score - fused[1].score).abs() < 1e-9);
    assert_eq!(fused[0].document_uri, "file://a-first.md");
    assert_eq!(fused[1].document_uri, "file://z-last.md");
}

#[test]
fn rrf_includes_items_present_in_only_one_list() {
    let vec_list = vec![sample_hit("only_vec", "d1", 0.99)];
    let mut lex = sample_hit("only_lex", "d2", 10.0);
    lex.score_vec = None;
    lex.score_lex = Some(10.0);
    let lex_list = vec![lex];

    let fused = fuse_rrf(&vec_list, &lex_list, 60.0);
    assert_eq!(fused.len(), 2);
    let ids: Vec<&str> = fused.iter().map(|h| h.chunk_id.as_str()).collect();
    assert!(ids.contains(&"only_vec"));
    assert!(ids.contains(&"only_lex"));
}

#[test]
fn collapse_limits_per_document() {
    let hits = vec![
        sample_hit("c1", "d1", 1.0),
        sample_hit("c2", "d1", 0.9),
        sample_hit("c3", "d1", 0.8),
        sample_hit("c4", "d2", 0.7),
        sample_hit("c5", "d2", 0.6),
    ];
    let out = collapse_by_document(hits, 2);
    assert_eq!(out.len(), 4);
    assert_eq!(out.iter().filter(|h| h.document_id == "d1").count(), 2);
    assert_eq!(out.iter().filter(|h| h.document_id == "d2").count(), 2);
    // Order preserved for kept items
    assert_eq!(out[0].chunk_id, "c1");
    assert_eq!(out[1].chunk_id, "c2");
    assert_eq!(out[2].chunk_id, "c4");
}

#[test]
fn min_score_filters() {
    let hits = vec![
        sample_hit("a", "d1", 0.9),
        sample_hit("b", "d1", 0.4),
        sample_hit("c", "d1", 0.1),
    ];
    let out = apply_min_score(hits, 0.5);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].chunk_id, "a");
}

#[test]
fn snippet_around_query_term() {
    let content = "alpha beta gamma delta epsilon zeta eta theta";
    let snip = make_snippet(content, Some("gamma"), 20).expect("snippet");
    assert!(snip.to_lowercase().contains("gamma"));
    // Should not be longer than max_chars + ellipsis markers.
    assert!(snip.chars().count() <= 20 + 2);
}

#[test]
fn snippet_survives_case_folding_that_changes_byte_length() {
    // `İ` lowercases to two chars (three bytes more than one ASCII byte), so a
    // match offset in the lowered text is not a char boundary in the original.
    let content = format!("{}İİİ needle tail", "İ".repeat(40));
    let snip = make_snippet(&content, Some("needle"), 12).expect("snippet");
    assert!(snip.contains("needle"), "{snip}");
}

#[test]
fn snippet_prefix_without_query() {
    let content = "hello world this is a long piece of text for testing";
    let snip = make_snippet(content, None, 11).expect("snippet");
    assert!(snip.starts_with("hello world") || snip.starts_with("hello"));
}

#[test]
fn tokenize_and_tf_score() {
    let terms = tokenize("Hello, WORLD! hello");
    assert_eq!(terms, vec!["hello", "world", "hello"]);
    let q = tokenize("hello world");
    let s = fts::term_frequency_score(&q, "hello hello world foo");
    assert!((s - 3.0).abs() < 1e-6); // hello x2 + world x1
}

#[test]
fn sanitize_stemmer_rejects_injection() {
    assert_eq!(fts::sanitize_stemmer("porter"), "porter");
    assert_eq!(fts::sanitize_stemmer("none"), "none");
    assert_eq!(fts::sanitize_stemmer("  German "), "german");
    assert_eq!(fts::sanitize_stemmer("x'; DROP TABLE"), "porter");
}

#[test]
fn search_lex_and_hybrid_with_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("search_test.duckdb");
    let store = Store::open(&path).expect("open");

    let now = Utc::now();
    let doc1 = Document {
        id: "d1".into(),
        uri: "uri://d1".into(),
        title: "Cats".into(),
        content: "cats and kittens play".into(),
        metadata_json: "{}".into(),
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    let doc2 = Document {
        id: "d2".into(),
        uri: "uri://d2".into(),
        title: "Dogs".into(),
        content: "dogs and puppies run".into(),
        metadata_json: "{}".into(),
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    store.upsert_document(&doc1).unwrap();
    store.upsert_document(&doc2).unwrap();

    let chunks = vec![
        Chunk {
            id: "c1".into(),
            document_id: "d1".into(),
            chunk_index: 0,
            content: "unique xylophone cats meow loudly".into(),
            embedding: vec![1.0, 0.0, 0.0],
            char_start: 0,
            char_end: 32,
            metadata_json: "{}".into(),
        },
        Chunk {
            id: "c2".into(),
            document_id: "d1".into(),
            chunk_index: 1,
            content: "more cats again cats cats".into(),
            embedding: vec![0.9, 0.1, 0.0],
            char_start: 33,
            char_end: 58,
            metadata_json: "{}".into(),
        },
        Chunk {
            id: "c3".into(),
            document_id: "d2".into(),
            chunk_index: 0,
            content: "dogs bark at the moon".into(),
            embedding: vec![0.0, 1.0, 0.0],
            char_start: 0,
            char_end: 21,
            metadata_json: "{}".into(),
        },
    ];
    store.insert_chunks(&chunks).unwrap();

    // Production lexical path (DuckDB BM25, or the TF fallback without FTS).
    let lex = search_lex(
        &store,
        "cats xylophone",
        10,
        &LexFilters::default(),
        "porter",
    )
    .unwrap();
    assert!(!lex.is_empty());
    assert!(lex[0].score_lex.is_some());
    // c1 has both cats + xylophone; c2 has many cats only
    assert!(lex.iter().any(|h| h.chunk_id == "c1"));

    // Vec mode via public search.
    let vec_hits = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 5,
            query_embedding: Some(vec![1.0, 0.0, 0.0]),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert!(!vec_hits.is_empty());
    assert!(vec_hits[0].score_vec.is_some());
    assert_eq!(vec_hits[0].chunk_id, "c1");

    // Hybrid: needs both embedding and text.
    let hybrid = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Hybrid,
            top_k: 5,
            query_text: Some("cats xylophone".into()),
            query_embedding: Some(vec![1.0, 0.0, 0.0]),
            max_chunks_per_document: Some(1),
            min_score: None,
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert!(!hybrid.is_empty());
    assert!(hybrid[0].score_rrf.is_some());
    // Diversity: at most one hit per document
    let mut seen = std::collections::HashSet::new();
    for h in &hybrid {
        assert!(seen.insert(h.document_id.clone()));
        assert!(h.snippet.is_some());
    }

    // min_score filters high threshold on vec scores (~1.0 max)
    let filtered = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 5,
            query_embedding: Some(vec![1.0, 0.0, 0.0]),
            min_score: Some(0.99),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    for h in &filtered {
        assert!(h.score >= 0.99);
    }

    // Backward-compatible search_chunks still works.
    let legacy = search_chunks(&store, &[1.0, 0.0, 0.0], 3, None).unwrap();
    assert!(!legacy.is_empty());
    assert!(legacy[0].score_vec.is_some());
}

#[test]
fn recency_half_life_boosts_newer_document() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("recency.duckdb")).unwrap();
    let now = Utc::now();
    for (id, age_days) in [("old", 120), ("new", 0)] {
        store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("uri://{id}"),
                title: id.into(),
                content: "same relevance".into(),
                metadata_json: "{}".into(),
                created_at: now - chrono::Duration::days(age_days),
                updated_at: now - chrono::Duration::days(age_days),
                ..Default::default()
            })
            .unwrap();
        store
            .insert_chunks(&[Chunk {
                id: format!("chunk-{id}"),
                document_id: id.into(),
                chunk_index: 0,
                content: "same relevance".into(),
                embedding: vec![1.0, 0.0],
                char_start: 0,
                char_end: 14,
                metadata_json: "{}".into(),
            }])
            .unwrap();
    }
    let hits = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 2,
            query_embedding: Some(vec![1.0, 0.0]),
            recency_half_life_days: Some(30.0),
            now: Some(now),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(hits[0].document_id, "new");
    assert!(hits[0].score > hits[1].score);
}

#[test]
fn search_vec_respects_wing_room_source_and_archived() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("search_scope.duckdb");
    let store = Store::open(&path).expect("open");
    let now = Utc::now();

    let active = Document {
        id: "active".into(),
        uri: "uri://active".into(),
        title: "Active".into(),
        content: "scoped active body".into(),
        metadata_json: "{}".into(),
        created_at: now,
        updated_at: now,
        wing: Some("research".into()),
        room: Some("rag".into()),
        source_file: Some("/vault/active.md".into()),
        layer: "raw".into(),
        status: "active".into(),
        ..Default::default()
    };
    let other_wing = Document {
        id: "other".into(),
        uri: "uri://other".into(),
        title: "Other".into(),
        content: "other wing body".into(),
        metadata_json: "{}".into(),
        created_at: now,
        updated_at: now,
        wing: Some("ops".into()),
        room: Some("runbooks".into()),
        source_file: Some("/vault/other.md".into()),
        layer: "wiki".into(),
        status: "active".into(),
        ..Default::default()
    };
    let archived = Document {
        id: "arch".into(),
        uri: "uri://arch".into(),
        title: "Archived".into(),
        content: "archived body".into(),
        metadata_json: "{}".into(),
        created_at: now,
        updated_at: now,
        wing: Some("research".into()),
        room: Some("rag".into()),
        source_file: Some("/vault/arch.md".into()),
        status: "archived".into(),
        ..Default::default()
    };
    store.upsert_document(&active).unwrap();
    store.upsert_document(&other_wing).unwrap();
    store.upsert_document(&archived).unwrap();

    let emb = vec![1.0f32, 0.0, 0.0];
    store
        .insert_chunks(&[
            Chunk {
                id: "c-active".into(),
                document_id: "active".into(),
                chunk_index: 0,
                content: "scoped active body".into(),
                embedding: emb.clone(),
                char_start: 0,
                char_end: 18,
                metadata_json: "{}".into(),
            },
            Chunk {
                id: "c-other".into(),
                document_id: "other".into(),
                chunk_index: 0,
                content: "other wing body".into(),
                embedding: emb.clone(),
                char_start: 0,
                char_end: 15,
                metadata_json: "{}".into(),
            },
            Chunk {
                id: "c-arch".into(),
                document_id: "arch".into(),
                chunk_index: 0,
                content: "archived body".into(),
                embedding: emb.clone(),
                char_start: 0,
                char_end: 13,
                metadata_json: "{}".into(),
            },
        ])
        .unwrap();

    // Selective scopes materialize only their matching chunks and never
    // populate the database-wide snapshot cache. This is stronger than
    // merely filtering a global ranking after it has been built.
    let scoped_cases = [
        (
            LexFilters {
                document_id: Some("active".into()),
                ..Default::default()
            },
            vec!["c-active"],
        ),
        (
            LexFilters {
                wing: Some("research".into()),
                ..Default::default()
            },
            vec!["c-active"],
        ),
        (
            LexFilters {
                room: Some("rag".into()),
                ..Default::default()
            },
            vec!["c-active"],
        ),
        (
            LexFilters {
                uri: Some("uri://other".into()),
                ..Default::default()
            },
            vec!["c-other"],
        ),
        (
            LexFilters {
                source_file: Some("/vault/other.md".into()),
                ..Default::default()
            },
            vec!["c-other"],
        ),
    ];
    for (filters, expected) in scoped_cases {
        let (snapshot, documents) = vector_search_inputs(&store, &filters).unwrap();
        let chunk_ids = snapshot
            .chunks
            .iter()
            .map(|chunk| chunk.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(chunk_ids, expected);
        assert_eq!(documents.only_ids().unwrap().len(), expected.len());
    }
    assert!(
        !vector_snapshots()
            .lock()
            .unwrap()
            .contains_key(&store.backend_key()),
        "scoped searches must not populate the global snapshot cache"
    );

    // Default: exclude archived; no wing filter → active + other.
    let open = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 10,
            query_embedding: Some(emb.clone()),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    let ids: Vec<_> = open.iter().map(|h| h.document_id.as_str()).collect();
    assert!(ids.contains(&"active"));
    assert!(ids.contains(&"other"));
    assert!(!ids.contains(&"arch"));
    if store.read().unwrap().disk_v2().is_some() {
        assert!(
            !vector_snapshots()
                .lock()
                .unwrap()
                .contains_key(&store.backend_key()),
            "DiskEngineV2 searches out-of-core + L1 HotTierCache without materializing a full-corpus RAM vector snapshot"
        );
        let stats = store.read().unwrap().disk_v2().unwrap().hot_cache_stats();
        assert!(
            stats.vec_query_misses >= 1 || stats.vec_query_hits >= 1,
            "L1 hot vector query cache should track vector queries"
        );
    } else {
        assert_eq!(
            vector_snapshots()
                .lock()
                .unwrap()
                .get(&store.backend_key())
                .unwrap()
                .chunks
                .len(),
            3,
            "the implicit active-status filter alone must retain the global cache path on in-memory stores"
        );
    }
    // Unscoped reads list only the hidden documents, not the active corpus.
    let (_, unscoped) = vector_search_inputs(&store, &LexFilters::default()).unwrap();
    match &unscoped {
        VectorDocumentScope::Excluding(ids) => {
            assert_eq!(
                ids.iter().map(String::as_str).collect::<Vec<_>>(),
                vec!["arch"]
            );
        }
        VectorDocumentScope::Only(_) => panic!("unscoped search must use an exclusion set"),
    }
    assert!(unscoped.contains("active") && !unscoped.contains("arch"));
    let (_, with_archived) = vector_search_inputs(
        &store,
        &LexFilters {
            include_archived: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(with_archived.contains("arch"));

    // With a current global snapshot in memory a scoped read reuses it
    // instead of re-parsing embeddings; the document lookup still scopes it.
    let (scoped_after_global, scoped_documents) = vector_search_inputs(
        &store,
        &LexFilters {
            wing: Some("research".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(scoped_after_global.chunks.len(), 3);
    assert_eq!(
        scoped_documents
            .only_ids()
            .unwrap()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["active"]
    );
    assert_eq!(
        vector_snapshots()
            .lock()
            .unwrap()
            .get(&store.backend_key())
            .unwrap()
            .chunks
            .len(),
        3,
        "a scoped read must not replace the global snapshot"
    );

    // Wing filter.
    let wing = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 10,
            query_embedding: Some(emb.clone()),
            wing: Some("research".into()),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(wing.len(), 1);
    assert_eq!(wing[0].document_id, "active");

    // source_file filter.
    let by_src = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 10,
            query_embedding: Some(emb.clone()),
            source_file: Some("/vault/other.md".into()),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(by_src.len(), 1);
    assert_eq!(by_src[0].document_id, "other");

    let by_layer = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 10,
            query_embedding: Some(emb.clone()),
            layer: Some("raw".into()),
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(by_layer.len(), 1);
    assert_eq!(by_layer[0].document_id, "active");

    // include_archived + wing.
    let with_arch = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 10,
            query_embedding: Some(emb),
            wing: Some("research".into()),
            room: Some("rag".into()),
            include_archived: true,
            ..SearchQuery::default()
        },
    )
    .unwrap();
    let arch_ids: std::collections::HashSet<_> =
        with_arch.iter().map(|h| h.document_id.as_str()).collect();
    assert!(arch_ids.contains("active"));
    assert!(arch_ids.contains("arch"));
    assert!(!arch_ids.contains("other"));
}

#[test]
fn scoped_vector_search_ranks_inside_scope_before_top_k() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("scoped_top_k.duckdb")).expect("open");
    let now = Utc::now();

    let target = Document {
        id: "target".into(),
        uri: "uri://target".into(),
        title: "Target".into(),
        content: "project result".into(),
        wing: Some("wanted".into()),
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    store.upsert_document(&target).unwrap();
    store
        .insert_chunks(&[Chunk {
            id: "chunk-target".into(),
            document_id: target.id.clone(),
            chunk_index: 0,
            content: target.content.clone(),
            embedding: vec![0.0, 1.0],
            char_start: 0,
            char_end: 14,
            metadata_json: "{}".into(),
        }])
        .unwrap();

    // More out-of-scope perfect matches than the candidate pool. The old
    // global-top-k-then-filter path returned no result for wing="wanted".
    for index in 0..55 {
        let id = format!("other-{index:02}");
        let document = Document {
            id: id.clone(),
            uri: format!("uri://{id}"),
            title: id.clone(),
            content: "global result".into(),
            wing: Some("other".into()),
            created_at: now,
            updated_at: now,
            ..Default::default()
        };
        store.upsert_document(&document).unwrap();
        store
            .insert_chunks(&[Chunk {
                id: format!("chunk-{id}"),
                document_id: id,
                chunk_index: 0,
                content: document.content,
                embedding: vec![1.0, 0.0],
                char_start: 0,
                char_end: 13,
                metadata_json: "{}".into(),
            }])
            .unwrap();
    }

    let hits = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Vec,
            top_k: 1,
            query_embedding: Some(vec![1.0, 0.0]),
            wing: Some("wanted".into()),
            timeout_ms: None,
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].document_id, "target");
    assert_eq!(hits[0].rank_vec, Some(1));

    // Hybrid must use the same scoped vector path, then retain both source
    // ranks and expose its stage diagnostics on the fused hit.
    let hybrid = search(
        &store,
        &SearchQuery {
            mode: SearchMode::Hybrid,
            top_k: 1,
            query_text: Some("project result".into()),
            query_embedding: Some(vec![1.0, 0.0]),
            wing: Some("wanted".into()),
            rrf_k: 37.0,
            timeout_ms: None,
            ..SearchQuery::default()
        },
    )
    .unwrap();
    assert_eq!(hybrid.len(), 1);
    assert_eq!(hybrid[0].document_id, "target");
    assert_eq!(hybrid[0].rank_vec, Some(1));
    assert_eq!(hybrid[0].rank_lex, Some(1));
    let explanation = hybrid[0].explanation.as_ref().unwrap();
    assert!(explanation.vec_ms.is_some());
    assert!(explanation.lex_ms.is_some());
    assert_eq!(explanation.rrf_k, Some(37.0));
}

#[test]
fn vector_snapshot_refreshes_after_chunk_generation_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("vector-generation.duckdb");
    let store = Store::open(&path).expect("open");
    let document = Document {
        id: "doc".into(),
        uri: "uri://doc".into(),
        title: "Document".into(),
        content: "first".into(),
        ..Default::default()
    };
    store.upsert_document(&document).unwrap();
    store
        .insert_chunks(&[Chunk {
            id: "before".into(),
            document_id: document.id.clone(),
            chunk_index: 0,
            content: "before content".into(),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 14,
            metadata_json: "{}".into(),
        }])
        .unwrap();

    let first = search_chunks(&store, &[1.0, 0.0], 1, None).unwrap();
    assert_eq!(first[0].chunk_id, "before");
    let first_generation = {
        let r = store.read().unwrap();
        fts::chunks_generation(&*r).unwrap()
    };

    store
        .replace_chunks_for_document(
            &document.id,
            &[Chunk {
                id: "after".into(),
                document_id: document.id.clone(),
                chunk_index: 0,
                content: "after content".into(),
                embedding: vec![0.0, 1.0],
                char_start: 0,
                char_end: 13,
                metadata_json: "{}".into(),
            }],
        )
        .unwrap();
    let second_generation = {
        let r = store.read().unwrap();
        fts::chunks_generation(&*r).unwrap()
    };
    assert!(second_generation > first_generation);

    let second = search_chunks(&store, &[0.0, 1.0], 1, None).unwrap();
    assert_eq!(second[0].chunk_id, "after");
    assert_eq!(second[0].content, "after content");
    if store.read().unwrap().disk_v2().is_some() {
        assert!(
            !vector_snapshots()
                .lock()
                .unwrap()
                .contains_key(&store.backend_key()),
            "DiskEngineV2 must not materialize a full-corpus RAM vector snapshot"
        );
    } else {
        let cached_generation = vector_snapshots()
            .lock()
            .unwrap()
            .get(&store.backend_key())
            .unwrap()
            .generation;
        assert_eq!(cached_generation, second_generation);
    }
}

#[test]
fn vector_snapshot_refreshes_after_embedding_only_update() {
    for in_memory in [false, true] {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("vector-embedding-only-generation.duckdb");
        let store = if in_memory {
            Store::open_in_memory().expect("open_in_memory")
        } else {
            Store::open(&path).expect("open")
        };
        for (document_id, chunk_id, embedding) in [
            ("a-target", "chunk-target", vec![1.0, 0.0]),
            ("z-rival", "chunk-rival", vec![0.0, 1.0]),
        ] {
            store
                .upsert_document(&Document {
                    id: document_id.into(),
                    uri: format!("uri://{document_id}"),
                    title: document_id.into(),
                    content: "unchanged searchable text".into(),
                    ..Default::default()
                })
                .unwrap();
            store
                .insert_chunks(&[Chunk {
                    id: chunk_id.into(),
                    document_id: document_id.into(),
                    chunk_index: 0,
                    content: "unchanged searchable text".into(),
                    embedding,
                    char_start: 0,
                    char_end: 25,
                    metadata_json: "{}".into(),
                }])
                .unwrap();
        }

        let before = search_chunks(&store, &[0.0, 1.0], 2, None).unwrap();
        assert_eq!(before[0].document_id, "z-rival");
        let gen_before = {
            let r = store.read().unwrap();
            fts::chunks_generation(&*r).unwrap()
        };
        if !in_memory {
            assert!(
                !vector_snapshots()
                    .lock()
                    .unwrap()
                    .contains_key(&store.backend_key()),
                "DiskEngineV2 must not materialize a full-corpus RAM vector snapshot"
            );
        } else {
            let cached_before = vector_snapshots()
                .lock()
                .unwrap()
                .get(&store.backend_key())
                .unwrap()
                .generation;
            assert_eq!(cached_before, gen_before);
        }

        let document = store.get_document("a-target").unwrap().unwrap();
        let chunks = store.list_chunks_for_document(&document.id).unwrap();
        store
            .update_chunk_embeddings_atomic(
                &document.id,
                document.revision,
                &chunks,
                &[vec![0.0, 1.0]],
                None,
            )
            .unwrap();

        let after = search_chunks(&store, &[0.0, 1.0], 2, None).unwrap();
        assert_eq!(after[0].document_id, "a-target");
        let gen_after = {
            let r = store.read().unwrap();
            fts::chunks_generation(&*r).unwrap()
        };
        assert!(gen_after > gen_before);
        if in_memory {
            let cached_after = vector_snapshots()
                .lock()
                .unwrap()
                .get(&store.backend_key())
                .unwrap()
                .generation;
            assert_eq!(cached_after, gen_after);
        }
    }
}

#[tokio::test]
async fn active_corpus_mutation_rejects_all_search_modes_and_releases_cleanly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("hybrid-source-sync-busy.duckdb");
    let store = Store::open(&path).expect("open");
    let document = Document {
        id: "project-doc".into(),
        uri: "uri://project-doc".into(),
        title: "Project document".into(),
        content: "needle".into(),
        wing: Some("project".into()),
        ..Default::default()
    };
    store.upsert_document(&document).unwrap();
    store
        .insert_chunks(&[Chunk {
            id: "project-chunk".into(),
            document_id: document.id.clone(),
            chunk_index: 0,
            content: document.content.clone(),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 6,
            metadata_json: "{}".into(),
        }])
        .unwrap();
    store.ensure_fts("porter").unwrap();
    store
        .insert_chunks(&[Chunk {
            id: "project-chunk-new".into(),
            document_id: document.id.clone(),
            chunk_index: 1,
            content: "fresh needle".into(),
            embedding: vec![1.0, 0.0],
            char_start: 7,
            char_end: 19,
            metadata_json: "{}".into(),
        }])
        .unwrap();

    let lifecycle_before = {
        let r = store.read().unwrap();
        fts::fts_generation_state(&*r).unwrap()
    };
    assert!(lifecycle_before.dirty);

    let sync_guard = store.corpus_mutation_lane().write_owned().await;
    let hybrid_query = SearchQuery {
        mode: SearchMode::Hybrid,
        top_k: 5,
        query_text: Some("needle".into()),
        query_embedding: Some(vec![1.0, 0.0]),
        wing: Some("project".into()),
        ..SearchQuery::default()
    };
    let lex_query = SearchQuery {
        mode: SearchMode::Lex,
        query_text: Some("needle".into()),
        wing: Some("project".into()),
        ..SearchQuery::default()
    };
    let vec_query = SearchQuery {
        mode: SearchMode::Vec,
        top_k: 5,
        query_embedding: Some(vec![1.0, 0.0]),
        wing: Some("project".into()),
        ..SearchQuery::default()
    };
    for query in [&lex_query, &vec_query, &hybrid_query] {
        let error = search(&store, query).unwrap_err();
        let AppError::Busy(message) = error else {
            panic!("expected retryable busy error, got {error}");
        };
        assert_eq!(
            message,
            "exclusive corpus mutation is active; retry search after it completes"
        );
        assert!(!message.contains("http"));
        assert!(!message.contains(&path.display().to_string()));
    }
    let lifecycle_while_busy = {
        let r = store.read().unwrap();
        fts::fts_generation_state(&*r).unwrap()
    };
    assert_eq!(lifecycle_while_busy, lifecycle_before);
    assert!(
        !vector_snapshots()
            .lock()
            .unwrap()
            .contains_key(&store.backend_key())
    );

    drop(sync_guard);
    let hits = search(&store, &hybrid_query).unwrap();
    assert!(hits.iter().any(|hit| hit.chunk_id == "project-chunk-new"));
    let lifecycle_after = {
        let r = store.read().unwrap();
        fts::fts_generation_state(&*r).unwrap()
    };
    assert!(!lifecycle_after.dirty);
    assert_eq!(
        lifecycle_after.rebuild_count,
        lifecycle_before.rebuild_count + 1
    );
}

#[test]
fn query_guards_and_multi_rrf_are_deterministic() {
    let empty = SearchQuery {
        mode: SearchMode::Lex,
        query_text: Some("  ".into()),
        ..SearchQuery::default()
    };
    assert!(
        validate_query(&empty)
            .unwrap_err()
            .to_string()
            .contains("must not be empty")
    );
    let too_long = SearchQuery {
        mode: SearchMode::Lex,
        query_text: Some("x".repeat(MAX_QUERY_CHARS + 1)),
        ..SearchQuery::default()
    };
    assert!(validate_query(&too_long).is_err());
    let too_many = SearchQuery {
        top_k: MAX_TOP_K + 1,
        ..SearchQuery::default()
    };
    assert!(
        validate_query(&too_many)
            .unwrap_err()
            .to_string()
            .contains("hard cap")
    );

    let lists = vec![
        vec![sample_hit("b", "d2", 1.0), sample_hit("a", "d1", 1.0)],
        vec![sample_hit("a", "d1", 1.0), sample_hit("b", "d2", 1.0)],
    ];
    let first = fuse_rrf_many(&lists, DEFAULT_RRF_K, 10);
    let second = fuse_rrf_many(&lists, DEFAULT_RRF_K, 10);
    assert_eq!(
        first.iter().map(|h| &h.chunk_id).collect::<Vec<_>>(),
        second.iter().map(|h| &h.chunk_id).collect::<Vec<_>>()
    );
    assert_eq!(first[0].chunk_id, "a");
    assert!(
        first[0]
            .explanation
            .as_ref()
            .unwrap()
            .reasons
            .contains(&"multi_query_rrf".into())
    );
}

#[test]
fn field_boosts_explain_title_uri_heading_pin_and_document_boost() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("boosts.duckdb")).unwrap();
    let document = Document {
        id: "d".into(),
        uri: "rag://exact-topic".into(),
        title: "Exact Topic".into(),
        content: "body".into(),
        metadata_json: "{}".into(),
        pinned: true,
        boost: 2.0,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        ..Default::default()
    };
    store.upsert_document(&document).unwrap();
    let mut hits = vec![SearchHit {
        chunk_id: "c".into(),
        document_id: "d".into(),
        document_title: document.title.clone(),
        document_uri: document.uri.clone(),
        chunk_index: 0,
        content: "body".into(),
        score: 1.0,
        heading_path: Some(vec!["Exact Topic".into()]),
        ..Default::default()
    }];
    let ranking = ranking_fields(&store, &hits).unwrap();
    apply_field_boosts(&ranking, &mut hits, Some("Exact Topic"));
    let reasons = &hits[0].explanation.as_ref().unwrap().reasons;
    for expected in [
        "exact_title_boost",
        "uri_match_boost",
        "heading_match_boost",
        "pinned_document_boost",
        "document_boost",
    ] {
        assert!(
            reasons.iter().any(|reason| reason == expected),
            "missing {expected}"
        );
    }
    assert!(hits[0].score > 3.0);
}

#[test]
fn neighbor_expansion_radius_is_clamped() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("neighbors.duckdb")).unwrap();
    let doc = Document {
        id: "long-doc".into(),
        uri: "wiki://long".into(),
        title: "Long document".into(),
        content: "long".into(),
        ..Default::default()
    };
    store.upsert_document(&doc).unwrap();
    let chunks: Vec<Chunk> = (0..100)
        .map(|i| Chunk {
            id: format!("long-chunk-{i}"),
            document_id: doc.id.clone(),
            chunk_index: i,
            content: format!("part {i}"),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 10,
            metadata_json: "{}".into(),
        })
        .collect();
    store.insert_chunks(&chunks).unwrap();
    let window = MAX_NEIGHBOR_RADIUS as usize * 2 + 1;
    // `usize::MAX as i32` is -1: an unclamped radius selected nothing at all.
    for requested in [1_000, usize::MAX] {
        let mut hits = vec![hit_from_chunk(
            &chunks[50],
            1.0,
            "Long document",
            "wiki://long",
        )];
        attach_context(
            &store,
            &mut hits,
            Some(ContextExpansion::Neighbors),
            requested,
        )
        .unwrap();
        let context = hits[0].context.as_ref().expect("neighbor context");
        assert_eq!(context.len(), window, "radius {requested}");
        assert_eq!(context[0].chunk_index, 50 - MAX_NEIGHBOR_RADIUS as i32);
    }
}

#[test]
fn search_context_budget_includes_expansion_and_zero_returns_no_hits() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("context-budget.duckdb")).unwrap();
    let doc = Document {
        id: "budget-doc".into(),
        uri: "wiki://budget".into(),
        title: "Budget document".into(),
        content: "expanded context".into(),
        ..Default::default()
    };
    store.upsert_document(&doc).unwrap();
    let chunks: Vec<Chunk> = (0..3)
        .map(|i| Chunk {
            id: format!("budget-chunk-{i}"),
            document_id: doc.id.clone(),
            chunk_index: i,
            content: "Русский expanded context 🦀 ".repeat(1_000),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 100,
            metadata_json: r#"{"heading_path":["Budget"]}"#.into(),
        })
        .collect();
    store.insert_chunks(&chunks).unwrap();
    for budget in [0, 1, 32] {
        let query = SearchQuery {
            top_k: 1,
            query_embedding: Some(vec![1.0, 0.0]),
            mode: SearchMode::Vec,
            max_context_tokens: Some(budget),
            context_expansion: Some(ContextExpansion::ParentSection),
            ..Default::default()
        };
        let hits = search(&store, &query).unwrap();
        let block = crate::search_pack::format_context_block(&hits);
        assert!(crate::search_pack::estimate_tokens(&block) <= budget);
        if budget < 32 {
            assert!(hits.is_empty());
        } else {
            assert_eq!(hits.len(), 1);
            assert!(hits[0].context.is_none());
            assert!(hits[0].snippet.is_none());
        }
    }
}

#[test]
fn diversity_refill_recovers_second_document_in_every_mode_without_scope_leaks() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("diversity-refill.duckdb")).unwrap();
    for (id, wing, count) in [
        ("dominant", "project", 60),
        ("second", "project", 1),
        ("foreign", "other", 80),
    ] {
        store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("doc://{id}"),
                title: id.into(),
                wing: Some(wing.into()),
                content: "needle".into(),
                ..Default::default()
            })
            .unwrap();
        let chunks: Vec<Chunk> = (0..count)
            .map(|index| Chunk {
                id: format!("{id}-{index}"),
                document_id: id.into(),
                chunk_index: index,
                content: if id == "second" {
                    "needle distant unrelated body".into()
                } else {
                    "needle needle needle needle".into()
                },
                embedding: if id == "second" {
                    vec![0.8, 0.6]
                } else {
                    vec![1.0, 0.0]
                },
                char_start: 0,
                char_end: 26,
                metadata_json: "{}".into(),
            })
            .collect();
        store.insert_chunks(&chunks).unwrap();
    }
    for mode in [SearchMode::Vec, SearchMode::Lex, SearchMode::Hybrid] {
        let query = SearchQuery {
            mode,
            top_k: 2,
            query_text: Some("needle".into()),
            query_embedding: Some(vec![1.0, 0.0]),
            wing: Some("project".into()),
            max_chunks_per_document: Some(1),
            timeout_ms: Some(10_000),
            ..Default::default()
        };
        let hits = search(&store, &query).unwrap();
        assert_eq!(hits.len(), 2, "mode={mode:?}");
        let ids: HashSet<_> = hits.iter().map(|hit| hit.document_id.as_str()).collect();
        assert_eq!(ids, HashSet::from(["dominant", "second"]), "mode={mode:?}");
        assert!(
            hits.iter().all(|hit| hit
                .explanation
                .as_ref()
                .unwrap()
                .reasons
                .contains(&"diversity_candidate_refill".into())),
            "mode={mode:?}"
        );
    }
}

#[test]
fn diversity_refill_capacity_ignores_duplicate_chunks_and_min_score_rejections() {
    let hits = vec![
        sample_hit("a", "one", 1.0),
        sample_hit("a", "one", 1.0),
        sample_hit("b", "one", 0.9),
        sample_hit("c", "two", 0.1),
    ];
    let query = SearchQuery {
        max_chunks_per_document: Some(1),
        min_score: Some(0.5),
        ..Default::default()
    };
    assert_eq!(diversity_capacity(&hits, &query), Some(1));
    assert_eq!(diversity_capacity(&hits, &SearchQuery::default()), None);
}

#[test]
fn diversity_refill_stops_at_bound_with_an_explicit_reason() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("diversity-cap.duckdb")).unwrap();
    store
        .upsert_document(&Document {
            id: "dominant".into(),
            uri: "doc://dominant".into(),
            title: "Dominant".into(),
            content: "needle".into(),
            ..Default::default()
        })
        .unwrap();
    let chunks: Vec<Chunk> = (0..MAX_DIVERSITY_CANDIDATES + 1)
        .map(|i| Chunk {
            id: format!("cap-{i}"),
            document_id: "dominant".into(),
            chunk_index: i as i32,
            content: "needle".into(),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 6,
            metadata_json: "{}".into(),
        })
        .collect();
    store.insert_chunks(&chunks).unwrap();
    let query = SearchQuery {
        top_k: 2,
        query_embedding: Some(vec![1.0, 0.0]),
        max_chunks_per_document: Some(1),
        // Not a promptness test: the 4 097-chunk scan outgrows any fixed wall on CI hardware.
        timeout_ms: None,
        ..Default::default()
    };
    let hits = search(&store, &query).unwrap();
    assert_eq!(hits.len(), 1);
    let explanation = hits[0].explanation.as_ref().unwrap();
    assert!(
        explanation
            .reasons
            .contains(&"diversity_candidate_cap_reached".into())
    );
    assert!(explanation.vec_ms.unwrap() > 0.0);
    let scoped = search(
        &store,
        &SearchQuery {
            document_id: Some("dominant".into()),
            ..query
        },
    )
    .unwrap();
    assert!(
        !scoped[0]
            .explanation
            .as_ref()
            .unwrap()
            .reasons
            .contains(&"diversity_candidate_refill".into())
    );
}

#[test]
fn scoped_vector_cache_sees_documents_moved_into_the_scope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("scoped-cache.duckdb")).unwrap();
    let now = Utc::now();
    for (id, wing) in [("inside", "research"), ("outside", "ops")] {
        store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("uri://{id}"),
                title: id.into(),
                content: format!("{id} body"),
                metadata_json: "{}".into(),
                created_at: now,
                updated_at: now,
                wing: Some(wing.into()),
                ..Default::default()
            })
            .unwrap();
        store
            .insert_chunks(&[Chunk {
                id: format!("c-{id}"),
                document_id: id.into(),
                chunk_index: 0,
                content: format!("{id} body"),
                embedding: vec![1.0, 0.0],
                char_start: 0,
                char_end: 10,
                metadata_json: "{}".into(),
            }])
            .unwrap();
    }
    let scoped = |store: &Store| {
        let mut ids: Vec<String> = search(
            store,
            &SearchQuery {
                mode: SearchMode::Vec,
                top_k: 10,
                query_embedding: Some(vec![1.0, 0.0]),
                wing: Some("research".into()),
                ..SearchQuery::default()
            },
        )
        .unwrap()
        .into_iter()
        .map(|hit| hit.document_id)
        .collect();
        ids.sort();
        ids
    };
    assert_eq!(scoped(&store), vec!["inside"]);

    // A metadata-only move does not advance the chunk generation.
    store
        .update_document_placement(
            "outside",
            &crate::models::PlacementUpdate {
                wing: Some("research".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .expect("moved");

    assert_eq!(scoped(&store), vec!["inside", "outside"]);
}

#[test]
fn refreshed_vector_snapshot_matches_a_full_rebuild() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("snapshot-refresh.duckdb")).unwrap();
    let now = Utc::now();
    let add = |id: &str, vectors: &[[f32; 2]]| {
        store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("uri://{id}"),
                title: id.into(),
                content: format!("{id} body"),
                metadata_json: "{}".into(),
                created_at: now,
                updated_at: now,
                ..Default::default()
            })
            .unwrap();
        let chunks: Vec<Chunk> = vectors
            .iter()
            .enumerate()
            .map(|(index, vector)| Chunk {
                id: format!("{id}-{index}"),
                document_id: id.into(),
                chunk_index: index as i32,
                content: format!("{id} chunk {index}"),
                embedding: vector.to_vec(),
                char_start: 0,
                char_end: 5,
                metadata_json: "{}".into(),
            })
            .collect();
        store.replace_chunks_for_document(id, &chunks).unwrap();
    };
    for index in 0..6 {
        add(
            &format!("doc{index}"),
            &[[1.0, index as f32], [index as f32, 1.0]],
        );
    }
    let previous = {
        let r = store.read().unwrap();
        let generation = fts::chunks_generation(&*r).unwrap();
        build_vector_snapshot(&*r, generation).unwrap()
    };

    // New document, replaced chunks, and an in-place embedding change.
    add("doc-new", &[[0.5, 0.5]]);
    add("doc2", &[[3.0, 4.0]]);
    {
        let mut w = store.write().unwrap();
        // An unscoped write: logged as "unknown", so the refresh lists all.
        fts::mark_fts_dirty(&mut *w).unwrap();
        // Chunk writers maintain the digest alongside the JSON.
        w.update_where(
            "chunks",
            lin::query::pred::eq("id", "doc4-1"),
            crate::db::lin_engine::RecBuilder::new()
                .str("embedding_json", "[0.0,2.0]")
                .i64(
                    "embedding_digest",
                    crate::db::store::embedding_digest("[0.0,2.0]"),
                )
                .build(),
        )
        .unwrap();
    }

    let r = store.read().unwrap();
    let generation = fts::chunks_generation(&*r).unwrap();
    let refreshed = refresh_vector_snapshot(&*r, &previous, generation, None).unwrap();
    let rebuilt = build_vector_snapshot(&*r, generation).unwrap();
    let view = |snapshot: &VectorSnapshot| {
        snapshot
            .chunks
            .iter()
            .map(|chunk| {
                (
                    chunk.id.clone(),
                    chunk.document_id.clone(),
                    chunk.chunk_index,
                    chunk.vector.to_vec(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(view(&refreshed), view(&rebuilt));
    assert_eq!(refreshed.generation, generation);
}

#[test]
fn scoped_vector_snapshot_refresh_matches_a_scoped_rebuild() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("scoped-refresh.duckdb")).unwrap();
    let now = Utc::now();
    let add = |id: &str, wing: &str, vectors: &[[f32; 2]]| {
        store
            .upsert_document(&Document {
                id: id.into(),
                uri: format!("uri://{id}"),
                title: id.into(),
                content: format!("{id} body"),
                metadata_json: "{}".into(),
                created_at: now,
                updated_at: now,
                wing: Some(wing.into()),
                ..Default::default()
            })
            .unwrap();
        let chunks: Vec<Chunk> = vectors
            .iter()
            .enumerate()
            .map(|(index, vector)| Chunk {
                id: format!("{id}-{index}-{}", vector[0]),
                document_id: id.into(),
                chunk_index: index as i32,
                content: format!("{id} chunk {index}"),
                embedding: vector.to_vec(),
                char_start: 0,
                char_end: 5,
                metadata_json: "{}".into(),
            })
            .collect();
        store.replace_chunks_for_document(id, &chunks).unwrap();
    };
    for index in 0..8 {
        let wing = if index % 2 == 0 { "alpha" } else { "beta" };
        add(
            &format!("doc{index}"),
            wing,
            &[[1.0, index as f32], [index as f32, 1.0]],
        );
    }
    let filters = LexFilters {
        wing: Some("alpha".into()),
        ..Default::default()
    };
    let (scoped_previous, global_previous) = {
        let r = store.read().unwrap();
        (
            build_vector_snapshot_with_filters(&*r, 1, Some(&filters)).unwrap(),
            build_vector_snapshot(&*r, 1).unwrap(),
        )
    };
    add("doc-new", "alpha", &[[0.5, 0.5]]);
    add("doc2", "alpha", &[[3.0, 4.0]]);

    let r = store.read().unwrap();
    let rebuilt = build_vector_snapshot_with_filters(&*r, 2, Some(&filters)).unwrap();
    let view = |snapshot: &VectorSnapshot| {
        snapshot
            .chunks
            .iter()
            .map(|chunk| (chunk.id.clone(), chunk.vector.to_vec()))
            .collect::<Vec<_>>()
    };
    for previous in [&scoped_previous, &global_previous] {
        let refreshed = refresh_vector_snapshot(&*r, previous, 2, Some(&filters)).unwrap();
        assert_eq!(view(&refreshed), view(&rebuilt));
    }
}

fn vector_test_document(store: &Store, id: &str, layer: &str, embedding: Vec<f32>) {
    store
        .upsert_document(&Document {
            id: id.into(),
            uri: format!("uri://{id}"),
            title: format!("Title {id}"),
            content: id.into(),
            layer: layer.into(),
            ..Default::default()
        })
        .unwrap();
    store
        .insert_chunks(&[Chunk {
            id: format!("c-{id}"),
            document_id: id.into(),
            chunk_index: 0,
            content: format!("content {id}"),
            embedding,
            char_start: 0,
            char_end: 1,
            metadata_json: "{}".into(),
        }])
        .unwrap();
}

#[test]
fn unscoped_vector_search_skips_orphan_chunks_without_losing_hits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("orphans.duckdb")).expect("open");
    vector_test_document(&store, "near", "raw", vec![1.0, 0.1]);
    vector_test_document(&store, "far", "raw", vec![0.0, 1.0]);
    // A chunk whose document row is gone, scoring above every real chunk.
    store
        .insert_chunks(&[Chunk {
            id: "c-orphan".into(),
            document_id: "missing".into(),
            chunk_index: 0,
            content: "orphan".into(),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 1,
            metadata_json: "{}".into(),
        }])
        .unwrap();

    let ids = |hits: &[SearchHit]| {
        hits.iter()
            .map(|hit| hit.document_id.clone())
            .collect::<Vec<_>>()
    };
    let hits = search_vec(&store, &[1.0, 0.0], 2, &LexFilters::default()).unwrap();
    assert_eq!(ids(&hits), vec!["near", "far"]);
    assert_eq!(hits[0].document_title, "Title near");

    // A document row removed after the snapshot was built, with its chunk
    // left behind and no chunk write: the cached snapshot still holds it.
    vector_test_document(&store, "late", "raw", vec![1.0, 0.0]);
    vector_test_document(&store, "tail", "raw", vec![0.0, 1.0]);
    let warm = search_vec(&store, &[1.0, 0.0], 1, &LexFilters::default()).unwrap();
    assert_eq!(ids(&warm), vec!["late"]);
    {
        let mut w = store.write().unwrap();
        w.delete_by_id("documents", "late").unwrap();
    }
    let hits = search_vec(&store, &[1.0, 0.0], 3, &LexFilters::default()).unwrap();
    assert_eq!(ids(&hits)[..2], ["near".to_string(), "far".to_string()]);
    assert_eq!(hits.len(), 3);
    assert!(!ids(&hits).iter().any(|id| id == "late"));

    // Creating the missing document row does not bump the chunk generation;
    // the cached snapshot must still serve the orphan's chunk once it has one.
    store
        .upsert_document(&Document {
            id: "missing".into(),
            uri: "uri://missing".into(),
            title: "Title missing".into(),
            content: "missing".into(),
            ..Default::default()
        })
        .unwrap();
    let hits = search_vec(&store, &[1.0, 0.0], 1, &LexFilters::default()).unwrap();
    assert_eq!(ids(&hits), vec!["missing"]);
}

#[test]
fn layer_only_vector_scope_lists_the_smaller_side() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("layers.duckdb")).expect("open");
    for index in 0..3 {
        vector_test_document(
            &store,
            &format!("raw{index}"),
            "raw",
            vec![1.0, index as f32],
        );
    }
    vector_test_document(&store, "wiki0", "wiki", vec![1.0, 0.0]);
    vector_test_document(&store, "nolayer", "raw", vec![1.0, 0.0]);
    {
        let mut w = store.write().unwrap();
        w.update_where(
            "documents",
            lin::query::pred::eq("id", "nolayer"),
            crate::db::lin_engine::RecBuilder::new()
                .opt_str("layer", None)
                .build(),
        )
        .unwrap();
    }
    let layer = |value: &str| LexFilters {
        layer: Some(value.into()),
        ..Default::default()
    };

    // raw matches 3 of 5: listed as the complement (wiki0 and the NULL layer).
    let (_, raw) = vector_search_inputs(&store, &layer("raw")).unwrap();
    match &raw {
        VectorDocumentScope::Excluding(ids) => {
            let mut ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
            ids.sort_unstable();
            assert_eq!(ids, vec!["nolayer", "wiki0"]);
        }
        VectorDocumentScope::Only(_) => panic!("a majority layer must use an exclusion set"),
    }
    // wiki matches 1 of 5: listed directly.
    let (_, wiki) = vector_search_inputs(&store, &layer("wiki")).unwrap();
    assert_eq!(
        wiki.only_ids()
            .unwrap()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["wiki0"]
    );

    let hits = |filters: &LexFilters| {
        let mut ids = search_vec(&store, &[1.0, 0.0], 10, filters)
            .unwrap()
            .into_iter()
            .map(|hit| hit.document_id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };
    assert_eq!(hits(&layer("raw")), vec!["raw0", "raw1", "raw2"]);
    assert_eq!(hits(&layer("wiki")), vec!["wiki0"]);
}

#[test]
fn change_log_refresh_matches_a_full_rebuild_and_falls_back_when_unscoped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("change-log.duckdb")).expect("open");
    let chunk = |doc: &str, index: i32, value: f32| Chunk {
        id: format!("{doc}-{index}"),
        document_id: doc.into(),
        chunk_index: index,
        content: format!("{doc} {index}"),
        embedding: vec![value, 1.0 - value],
        char_start: 0,
        char_end: 1,
        metadata_json: "{}".into(),
    };
    for (n, doc) in ["a", "b", "c", "d"].iter().enumerate() {
        store
            .upsert_document(&Document {
                id: (*doc).into(),
                uri: format!("uri://{doc}"),
                title: (*doc).into(),
                content: (*doc).into(),
                ..Default::default()
            })
            .unwrap();
        store
            .insert_chunks(&[chunk(doc, 0, n as f32 / 10.0), chunk(doc, 1, 0.5)])
            .unwrap();
    }
    let snapshot = |store: &Store| {
        let r = store.read().unwrap();
        let generation = fts::chunks_generation(&*r).unwrap();
        build_vector_snapshot(&*r, generation).unwrap()
    };
    let view = |snapshot: &VectorSnapshot| {
        snapshot
            .chunks
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    c.document_id.clone(),
                    c.chunk_index,
                    c.embedding_hash,
                    c.vector.to_vec(),
                )
            })
            .collect::<Vec<_>>()
    };
    let previous = snapshot(&store);

    // Scoped writes: replace, delete, insert, re-embed.
    store
        .replace_chunks_for_document("a", &[chunk("a", 0, 0.9), chunk("a", 2, 0.3)])
        .unwrap();
    store.delete_document("b").unwrap();
    store
        .upsert_document(&Document {
            id: "e".into(),
            uri: "uri://e".into(),
            title: "e".into(),
            content: "e".into(),
            ..Default::default()
        })
        .unwrap();
    store.insert_chunks(&[chunk("e", 0, 0.7)]).unwrap();
    let c_chunks = store.list_chunks_for_document("c").unwrap();
    let c_revision = store.get_document("c").unwrap().unwrap().revision;
    store
        .update_chunk_embeddings_atomic(
            "c",
            c_revision,
            &c_chunks,
            &[vec![0.2, 0.8], vec![0.6, 0.4]],
            None,
        )
        .unwrap();

    {
        let r = store.read().unwrap();
        let generation = fts::chunks_generation(&*r).unwrap();
        let documents = fts::changed_documents_since(&*r, previous.generation, generation)
            .unwrap()
            .expect("every generation logged with its documents");
        let mut documents: Vec<_> = documents.into_iter().collect();
        documents.sort();
        assert_eq!(documents, vec!["a", "b", "c", "e"]);
        let refreshed = refresh_vector_snapshot(&*r, &previous, generation, None).unwrap();
        let rebuilt = build_vector_snapshot(&*r, generation).unwrap();
        assert_eq!(view(&refreshed), view(&rebuilt));
    }

    // An unscoped write (raw mutation plus plain mark_fts_dirty) forces a full listing.
    let previous = snapshot(&store);
    {
        let mut w = store.write().unwrap();
        fts::mark_fts_dirty(&mut *w).unwrap();
        w.delete_where("chunks", lin::query::pred::eq("document_id", "d"))
            .unwrap();
        let generation = fts::chunks_generation(&*w).unwrap();
        assert!(
            fts::changed_documents_since(&*w, previous.generation, generation)
                .unwrap()
                .is_none()
        );
        let refreshed = refresh_vector_snapshot(&*w, &previous, generation, None).unwrap();
        let rebuilt = build_vector_snapshot(&*w, generation).unwrap();
        assert_eq!(view(&refreshed), view(&rebuilt));
        assert!(refreshed.chunks.iter().all(|c| c.document_id != "d"));
    }
}

fn parent_fixture_store() -> (tempfile::TempDir, Store) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("parent.duckdb")).unwrap();
    let doc = Document {
        id: "parent-doc".into(),
        uri: "rag://parent-doc".into(),
        title: "Parent document".into(),
        content: "leader body leaf one leaf two".into(),
        ..Default::default()
    };
    store.upsert_document(&doc).unwrap();
    let chunk = |id: &str, index: i32, content: &str, metadata: &str| Chunk {
        id: id.into(),
        document_id: doc.id.clone(),
        chunk_index: index,
        content: content.into(),
        embedding: vec![1.0, 0.0],
        char_start: 0,
        char_end: 1,
        metadata_json: metadata.into(),
    };
    store
        .insert_chunks(&[
            chunk("c0", 0, "leader body", "{}"),
            chunk("c1", 1, "leaf one", r#"{"parent_chunk_id":"c0"}"#),
            chunk("c2", 2, "leaf two", r#"{"parent_chunk_id":"c0"}"#),
        ])
        .unwrap();
    (root, store)
}

#[test]
fn context_expansion_parse_accepts_parent() {
    assert_eq!(
        ContextExpansion::parse("parent").unwrap(),
        ContextExpansion::Parent
    );
    assert_eq!(
        ContextExpansion::parse("parent_chunk").unwrap(),
        ContextExpansion::Parent
    );
    assert!(ContextExpansion::parse("bogus").is_err());
}

#[test]
fn insert_chunks_mirrors_parent_column_from_metadata() {
    let (_root, store) = parent_fixture_store();
    let r = store.read().unwrap();
    let linked = r
        .get_by_id("chunks", "c1")
        .unwrap()
        .and_then(|row| crate::db::lin_engine::cell_opt_string(&row, "parent_chunk_id"));
    assert_eq!(linked.as_deref(), Some("c0"));
    let plain = r
        .get_by_id("chunks", "c0")
        .unwrap()
        .and_then(|row| crate::db::lin_engine::cell_opt_string(&row, "parent_chunk_id"));
    assert_eq!(plain, None);
}

#[test]
fn expand_parent_returns_section_once_for_shared_parent() {
    let (_root, store) = parent_fixture_store();
    let query = SearchQuery {
        top_k: 3,
        query_embedding: Some(vec![1.0, 0.0]),
        mode: SearchMode::Vec,
        context_expansion: Some(ContextExpansion::Parent),
        ..Default::default()
    };
    let hits = search(&store, &query).unwrap();
    assert_eq!(hits.len(), 3);

    let first_leaf = hits.iter().find(|h| h.chunk_id == "c1").unwrap();
    assert!(
        first_leaf.content.contains("leader body")
            && first_leaf.content.contains("leaf one")
            && first_leaf.content.contains("leaf two"),
        "first leaf expands to the full section: {}",
        first_leaf.content
    );
    let section_chunks = first_leaf.context.as_ref().unwrap();
    assert_eq!(
        section_chunks
            .iter()
            .map(|c| c.chunk_id.as_str())
            .collect::<Vec<_>>(),
        vec!["c0", "c1", "c2"]
    );

    let second_leaf = hits.iter().find(|h| h.chunk_id == "c2").unwrap();
    assert_eq!(
        second_leaf.content, "leaf two",
        "shared parent is deduped: later leaf keeps its own body"
    );

    // The parent chunk itself has no stored parent and stays unchanged.
    let leader = hits.iter().find(|h| h.chunk_id == "c0").unwrap();
    assert_eq!(leader.content, "leader body");
}

#[test]
fn expand_parent_without_parent_keeps_own_body() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("parent-null.duckdb")).unwrap();
    let doc = Document {
        id: "solo-doc".into(),
        uri: "rag://solo".into(),
        title: "Solo".into(),
        content: "standalone chunk".into(),
        ..Default::default()
    };
    store.upsert_document(&doc).unwrap();
    store
        .insert_chunks(&[Chunk {
            id: "solo".into(),
            document_id: doc.id.clone(),
            chunk_index: 0,
            content: "standalone chunk".into(),
            embedding: vec![1.0, 0.0],
            char_start: 0,
            char_end: 1,
            metadata_json: "{}".into(),
        }])
        .unwrap();
    let query = SearchQuery {
        top_k: 1,
        query_embedding: Some(vec![1.0, 0.0]),
        mode: SearchMode::Vec,
        context_expansion: Some(ContextExpansion::Parent),
        ..Default::default()
    };
    let hits = search(&store, &query).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].content, "standalone chunk");
    let context = hits[0].context.as_ref().unwrap();
    assert_eq!(context.len(), 1);
    assert_eq!(context[0].chunk_id, "solo");
}

#[test]
fn lex_applies_heading_match_boost_and_skips_empty_uri_and_negative_boost_inversion() {
    let store = Store::open_in_memory().unwrap();
    let doc_heading = Document {
        id: "h1".into(),
        uri: "text://alpha-guide".into(),
        title: "Unrelated Title".into(),
        content: "deployment overview".into(),
        ..Default::default()
    };
    let mut doc_plain = Document {
        id: "p1".into(),
        uri: "text://beta-guide".into(),
        title: "Another Title".into(),
        content: "deployment overview".into(),
        ..Default::default()
    };
    doc_plain.boost = 2.0;
    doc_plain.pinned = true;
    store.documents().upsert_document(&doc_heading).unwrap();
    store.documents().upsert_document(&doc_plain).unwrap();
    store
        .chunks()
        .insert_chunks(&[
            Chunk {
                id: "ch-h1".into(),
                document_id: "h1".into(),
                chunk_index: 0,
                content: "deployment overview".into(),
                embedding: vec![-1.0, 0.0],
                char_start: 0,
                char_end: 19,
                metadata_json: r#"{"heading_path":["Deployment"],"section":"Deployment"}"#.into(),
            },
            Chunk {
                id: "ch-p1".into(),
                document_id: "p1".into(),
                chunk_index: 0,
                content: "deployment overview".into(),
                embedding: vec![-0.5, 0.866_025_4],
                char_start: 0,
                char_end: 19,
                metadata_json: "{}".into(),
            },
        ])
        .unwrap();

    // 1. Lex search must hydrate `heading_path` before `apply_field_boosts`.
    let lex_hits = search(
        &store,
        &SearchQuery {
            query_text: Some("deployment".into()),
            mode: SearchMode::Lex,
            top_k: 5,
            ..Default::default()
        },
    )
    .unwrap();
    let heading_hit = lex_hits.iter().find(|h| h.chunk_id == "ch-h1").unwrap();
    assert!(
        heading_hit
            .explanation
            .as_ref()
            .unwrap()
            .reasons
            .contains(&"heading_match_boost".to_string()),
        "{:?}",
        heading_hit.explanation
    );

    // 2. Punctuation-only query must not trigger `uri_match_boost` on empty `terms`.
    let mut hits = lex_hits;
    let ranking = ranking_fields(&store, &hits).unwrap();
    for hit in &mut hits {
        if let Some(exp) = &mut hit.explanation {
            exp.reasons.clear();
        }
    }
    apply_field_boosts(&ranking, &mut hits, Some("---"));
    for hit in &hits {
        assert!(
            !hit.explanation
                .as_ref()
                .unwrap()
                .reasons
                .contains(&"uri_match_boost".to_string())
        );
    }

    // 3. Negative cosine score must not be made more negative by multiplicative boosts.
    let mut neg_hit = SearchHit {
        chunk_id: "ch-p1".into(),
        document_id: "p1".into(),
        score: -0.25,
        ..Default::default()
    };
    let mut unboosted_neg = SearchHit {
        chunk_id: "ch-h1".into(),
        document_id: "h1".into(),
        score: -0.25,
        ..Default::default()
    };
    apply_field_boosts(
        &ranking,
        std::slice::from_mut(&mut neg_hit),
        Some("deployment"),
    );
    apply_field_boosts(
        &ranking,
        std::slice::from_mut(&mut unboosted_neg),
        Some("other"),
    );
    assert!(neg_hit.score >= unboosted_neg.score);
}
