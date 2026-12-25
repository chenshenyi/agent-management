//! 分層：找出繞回去的連線，決定每個節點在第幾層。

use super::super::Graph;

/// 深度優先找出會繞回去的連線；分層時當成反方向
pub fn reversed(graph: &Graph) -> Vec<bool> {
    let mut back = vec![false; graph.edges.len()];
    // 0 沒走過、1 在路徑上、2 走完了
    let mut seen = vec![0_u8; graph.nodes.len()];
    let mut out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); graph.nodes.len()];
    for (index, edge) in graph.edges.iter().enumerate() {
        if let Some(list) = out.get_mut(edge.from) {
            list.push((index, edge.to));
        }
    }
    for start in 0..graph.nodes.len() {
        let mut stack = vec![(start, 0_usize)];
        while let Some(&(node, next)) = stack.last() {
            if next == 0 {
                if seen.get(node) != Some(&0) {
                    stack.pop();
                    continue;
                }
                if let Some(mark) = seen.get_mut(node) {
                    *mark = 1;
                }
            }
            if let Some(top) = stack.last_mut() {
                top.1 = next.saturating_add(1);
            }
            let Some(&(edge, to)) = out.get(node).and_then(|list| list.get(next)) else {
                if let Some(mark) = seen.get_mut(node) {
                    *mark = 2;
                }
                stack.pop();
                continue;
            };
            match seen.get(to) {
                Some(1) => {
                    if let Some(mark) = back.get_mut(edge) {
                        *mark = true;
                    }
                }
                Some(0) => stack.push((to, 0)),
                _ => {}
            }
        }
    }
    back
}

/// 每個節點放在所有前面節點的下一層
pub fn ranks(graph: &Graph, back: &[bool]) -> Vec<usize> {
    let mut rank = vec![0_usize; graph.nodes.len()];
    for _ in 0..graph.nodes.len() {
        let mut moved = false;
        for (edge, &reverse) in graph.edges.iter().zip(back) {
            let (from, to) = if reverse { (edge.to, edge.from) } else { (edge.from, edge.to) };
            if from == to {
                continue;
            }
            let wanted = rank.get(from).map_or(0, |one| one.saturating_add(1));
            if let Some(current) = rank.get_mut(to)
                && *current < wanted
            {
                *current = wanted;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    rank
}
