use super::svg;

fn drawn(source: &str) -> String {
    svg(source).unwrap_or_else(|| panic!("not drawn: {source}"))
}

#[test]
fn flowcharts_show_every_label() {
    let picture = drawn(
        "flowchart TD\n  A[使用者送出訊息] --> B{agent 在跑嗎}\n  B -->|是| C[排進佇列]; B -- 否 --> D[(啟動 claude)]\n\
         \x20 subgraph 背景執行\n    C -.-> D\n  end\n  D ==> E([顯示回覆]) & F((完))\n  F --> A\n\
         \x20 classDef hot fill:#f96\n  class F hot\n  E:::hot --- G{{\"a ] b\"}}",
    );
    for label in ["使用者送出訊息", "agent 在跑嗎", ">是<", ">否<", "排進佇列", "背景執行", "a ] b"]
    {
        assert!(picture.contains(label), "{label}");
    }
}

#[test]
fn state_diagrams_and_sequences_are_drawn() {
    let state = drawn(
        "stateDiagram-v2\n  [*] --> 閒置\n  閒置 --> 執行中: 送出\n  state 執行中外 {\n    a --> b\n  }\n  執行中 --> [*]",
    );
    assert!(state.contains("閒置") && state.contains("送出"));
    let sequence = drawn(
        "sequenceDiagram\n  autonumber\n  participant U as 使用者\n  U->>+A: 送出\n  loop 直到完成\n    A-->>U: 回覆\n  end\n\
         \x20 alt 好\n    A->>A: 自己\n  else 不好\n    A-xU: 失敗\n  end\n  Note over U,A: 暫停\n  A-->>-U: 通知",
    );
    for label in ["使用者", "1. 送出", "loop", "[直到完成]", "[不好]", "暫停", "通知"] {
        assert!(sequence.contains(label), "{label}");
    }
}

#[test]
fn what_is_not_understood_is_not_drawn() {
    for source in [
        "",
        "pie title x",
        "flowchart TD",
        "flowchart TD\n A[沒有收尾 --> B",
        "flowchart TD\n A -->",
        "flowchart TD\n subgraph s\n A\n end\n B --> s",
        "flowchart TD\n subgraph s\n A",
        "flowchart TD\n A@{ shape: rect }",
        "stateDiagram\n note right of A: x",
        "sequenceDiagram\n box 群組\n end",
        "sequenceDiagram\n loop x\n A->>B: y",
    ] {
        assert_eq!(svg(source), None, "{source}");
    }
}

#[test]
fn text_cannot_become_markup() {
    let picture = drawn("flowchart LR\n A[\"<script> & </text>\"] --> B");
    assert!(!picture.contains("<script>") && picture.contains("&lt;script&gt; &amp;"));
}

#[test]
fn large_input_is_refused_and_long_chains_finish() {
    assert_eq!(svg(&format!("flowchart TD\n{}", "A-->B\n".repeat(4000))), None);
    let chain: Vec<String> = (0..149).map(|one| format!("n{one}-->n{}", one + 1)).collect();
    let chain = chain.join("\n");
    assert!(svg(&format!("flowchart TD\n{chain}\nn149-->n0")).is_some());
}

proptest::proptest! {
    #[test]
    fn any_input_does_not_panic(head in "(flowchart TD|sequenceDiagram|stateDiagram-v2)", body in "[\\n A-C\\[\\](){}<>|&:;.=*+\"ox\\-]{0,80}") {
        let _picture = svg(&format!("{head}\n{body}"));
    }
}

#[test]
fn state_classes_and_concurrency() {
    let picture =
        drawn("stateDiagram-v2\n [*] --> Moving:::fast\n Moving:::fast --> Still:::slow: stop\n Still:::slow");
    assert!(!picture.contains("fast") && !picture.contains("slow") && picture.contains(">stop<"));
    assert_eq!(svg("stateDiagram-v2\n state A {\n a --> b\n --\n c --> d\n }"), None);
}

#[test]
fn link_ends_are_told_apart() {
    let plain = drawn("flowchart LR\n A --- B");
    assert!(drawn("flowchart LR\n A --x B") != plain && drawn("flowchart LR\n A --o B") != plain);
    assert_eq!(svg("flowchart LR\n A --> B\n style --> C"), None);
}

#[test]
fn a_frame_never_takes_in_a_stranger() {
    let outside = "flowchart TD\n subgraph S\n A\n C\n end\n A-->B\n B-->C";
    assert!(svg(outside).is_some());
    let titled =
        "flowchart TD\n subgraph one[Background workers]\n A\n end\n subgraph two[Background workers]\n B\n end";
    assert!(svg(titled).is_some());
}

#[test]
fn what_would_take_too_long_is_refused() {
    let chain: Vec<String> = (0..149).map(|one| format!("n{one}-->n{}\n", one + 1)).collect();
    let chain = chain.concat();
    let long = format!("flowchart TD\n{chain}{}", "n0-->n149\n".repeat(150));
    assert_eq!(svg(&long), None);
    let deep = format!("flowchart TD\n{}A\n{}", "subgraph s\n".repeat(6), "end\n".repeat(6));
    assert_eq!(svg(&deep), None);
}
