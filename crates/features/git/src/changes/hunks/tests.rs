use super::{patch, split};

const DIFF: &[u8] = b"diff --git a/a b b/a b\nindex 1..2 100644\n--- a/a b\t\n+++ b/a b\t\n@@ -1,2 +1,3 @@\n x\n+y\n z\n@@ -10 +11,0 @@ fn f\n-gone\n";

#[test]
fn recounts_the_other_side_for_the_picked_hunks_only() {
    let file = split(DIFF).unwrap();
    assert_eq!(file.hunks.len(), 2);
    let second = |reverse| String::from_utf8(patch(&file, &[1], reverse).unwrap()).unwrap();
    // 暫存第二段：index 是舊的那一側，前一段沒套，所以新側跟舊側對齊
    assert_eq!(second(false), "--- a/a b\t\n+++ b/a b\t\n@@ -10,1 +9,0 @@ fn f\n-gone\n");
    // 取消暫存第二段：index 是新的那一側
    assert_eq!(second(true), "--- a/a b\t\n+++ b/a b\t\n@@ -12,1 +11,0 @@ fn f\n-gone\n");
}

#[test]
fn only_one_file_that_is_not_in_conflict_can_be_split() {
    for diff in [&b""[..], b"diff --cc a\n@@@ -1 -1 +1 @@@\n", &[DIFF, DIFF].concat()] {
        assert_eq!(split(diff), None, "{}", String::from_utf8_lossy(diff));
    }
}
