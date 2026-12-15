use kora_core::{
    extract_entities, CreateMemoryInput, GraphNode, KoraEngine, LocalBilingualEmbedder, NoteInput,
};
use tempfile::TempDir;

fn engine() -> (KoraEngine, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let engine =
        KoraEngine::open(Some(dir.path()), Box::new(LocalBilingualEmbedder)).expect("open");
    (engine, dir)
}

fn note(title: &str, body: &str, space: &str) -> NoteInput {
    NoteInput {
        title: title.to_string(),
        body: body.to_string(),
        space: space.to_string(),
        tags: Vec::new(),
        source: "human".to_string(),
    }
}

fn by_name<'a>(nodes: &'a [GraphNode], name: &str) -> &'a GraphNode {
    nodes
        .iter()
        .find(|node| node.name == name)
        .unwrap_or_else(|| panic!("missing entity {name} in {:?}", names(nodes)))
}

fn names(nodes: &[GraphNode]) -> Vec<&str> {
    nodes.iter().map(|node| node.name.as_str()).collect()
}

#[test]
fn bilingual_notes_build_entities_edges_neighbors_and_glossary() {
    let extracted = extract_entities(
        "This Multi-UAV 辅助的 MEC uses sqlite-vec AND [[GRPO]] WITH #uav-mec-rl FROM the lab.",
        &[],
        &[],
    );
    let kinds: Vec<(&str, &str)> = extracted
        .iter()
        .map(|(name, kind)| (name.as_str(), kind.as_str()))
        .collect();
    assert!(kinds.contains(&("Multi-UAV", "term")));
    assert!(kinds.contains(&("MEC", "term")));
    assert!(kinds.contains(&("sqlite-vec", "term")));
    assert!(kinds.contains(&("GRPO", "wikilink")));
    assert!(kinds.contains(&("uav-mec-rl", "tag")));
    for banned in ["This", "AND", "WITH", "FROM", "The", "辅助的", "的"] {
        assert!(
            extracted.iter().all(|(name, _)| name != banned),
            "unexpected entity {banned}: {kinds:?}"
        );
    }

    let (engine, _dir) = engine();
    engine
        .create_note(&note(
            "mec scene",
            "This Multi-UAV 辅助的 MEC uses sqlite-vec AND [[GRPO]] WITH #uav-mec-rl FROM the lab.",
            "uav-mec-rl",
        ))
        .unwrap();
    engine
        .create_note(&note(
            "fastapi note",
            "FastAPI serves the agent bridge.",
            "agent-pkb",
        ))
        .unwrap();

    let snapshot = engine.graph_snapshot(Some("uav-mec-rl"), 32).unwrap();
    let names_in_space = names(&snapshot.nodes);
    assert!(names_in_space.contains(&"Multi-UAV"), "{names_in_space:?}");
    assert!(names_in_space.contains(&"MEC"), "{names_in_space:?}");
    assert!(names_in_space.contains(&"sqlite-vec"), "{names_in_space:?}");
    assert!(names_in_space.contains(&"GRPO"), "{names_in_space:?}");
    assert!(names_in_space.contains(&"uav-mec-rl"), "{names_in_space:?}");
    assert!(!names_in_space.contains(&"FastAPI"), "{names_in_space:?}");
    assert_eq!(by_name(&snapshot.nodes, "GRPO").kind, "wikilink");
    assert_eq!(by_name(&snapshot.nodes, "uav-mec-rl").kind, "tag");
    assert!(!by_name(&snapshot.nodes, "GRPO").doc_ids.is_empty());

    let grpo = by_name(&snapshot.nodes, "GRPO").id.clone();
    let mec = by_name(&snapshot.nodes, "MEC").id.clone();
    assert!(
        snapshot.edges.iter().any(|edge| {
            (edge.src_id == grpo && edge.dst_id == mec)
                || (edge.src_id == mec && edge.dst_id == grpo)
        }),
        "edges={:?}",
        snapshot.edges
    );

    engine
        .create_note(&note("hop one", "MAPPO coordinates [[GRPO]]", "uav-mec-rl"))
        .unwrap();
    engine
        .create_note(&note(
            "hop two",
            "[[GRPO]] compares with DPO",
            "small-model-rl",
        ))
        .unwrap();

    let one_hop = engine.graph_neighbors("mappo", 1, 20).unwrap();
    let one_names = names(&one_hop.nodes);
    assert!(one_names.contains(&"GRPO"), "{one_names:?}");
    assert!(!one_names.contains(&"DPO"), "{one_names:?}");
    assert_eq!(one_hop.matched.name, "MAPPO");
    assert!(!one_hop.doc_ids.is_empty());

    let two_hop = engine.graph_neighbors("MAPPO", 2, 20).unwrap();
    let two_names = names(&two_hop.nodes);
    assert!(two_names.contains(&"GRPO"), "{two_names:?}");
    assert!(two_names.contains(&"DPO"), "{two_names:?}");
    assert!(two_hop
        .edges
        .iter()
        .any(|edge| { edge.relation == "co_occurs" && edge.weight > 0.0 }));

    engine
        .create_memory(&CreateMemoryInput {
            text: "ZXCVBN anchors the glossary".to_string(),
            kind: Some("principle".to_string()),
            space: Some("uav-mec-rl".to_string()),
            pinned: true,
            ..CreateMemoryInput::default()
        })
        .unwrap();
    engine
        .create_note(&note(
            "rare term",
            "QWERT appears once in the corpus.",
            "general",
        ))
        .unwrap();

    let glossary = engine.export_glossary(None, 180).unwrap();
    assert!(!glossary.terms.is_empty());
    assert!(glossary.token_estimate <= 180);
    assert_eq!(glossary.terms[0].term, "ZXCVBN");
    assert!(glossary.prompt.starts_with("ZXCVBN"));
    let qwert = glossary
        .terms
        .iter()
        .position(|entry| entry.term == "QWERT")
        .expect("QWERT ranked");
    assert!(qwert > 0);

    let tight = engine.export_glossary(None, 1).unwrap();
    assert!(tight.token_estimate <= 1);
    assert_eq!(tight.prompt, "ZXCVBN");
    assert!(tight.terms.iter().all(|entry| entry.term == "ZXCVBN"));

    let rebuilt = engine.rebuild_graph().unwrap();
    assert!(rebuilt.notes_indexed >= 4);
    assert!(rebuilt.entity_count > 0);
    let with_notes = engine
        .graph_snapshot_with_options(Some("uav-mec-rl"), 32, true, 1, None)
        .unwrap();
    assert!(with_notes.nodes.iter().any(|node| node.kind == "note"));
    assert!(with_notes
        .edges
        .iter()
        .any(|edge| edge.relation == "mentions"));
    let term_kinds = ["term".to_string()];
    let terms = engine
        .graph_snapshot_with_options(None, 32, false, 1, Some(&term_kinds))
        .unwrap();
    assert!(terms.nodes.iter().all(|node| node.kind == "term"));
}

#[test]
fn glossary_includes_tagged_domain_terms() {
    let (engine, _tmp) = engine();
    engine
        .create_note(&NoteInput {
            title: "Multi-UAV MEC Offloading".to_string(),
            body: "Joint Multi-UAV trajectory and MEC task offloading with MAPPO.".to_string(),
            space: "uav-mec-rl".to_string(),
            tags: vec![
                "Multi-UAV".to_string(),
                "MEC".to_string(),
                "MAPPO".to_string(),
            ],
            source: "manual".to_string(),
        })
        .unwrap();

    let glossary = engine.export_glossary(Some("uav-mec-rl"), 180).unwrap();
    assert!(
        glossary.terms.iter().any(|entry| entry.term == "Multi-UAV"),
        "expected Multi-UAV in glossary, got: {:?}",
        glossary.prompt
    );
    assert!(
        glossary.terms.iter().any(|entry| entry.term == "MEC"),
        "expected MEC in glossary, got: {:?}",
        glossary.prompt
    );
    assert!(
        glossary.terms.iter().any(|entry| entry.term == "MAPPO"),
        "expected MAPPO in glossary, got: {:?}",
        glossary.prompt
    );
}
