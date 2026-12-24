//! # quilt-opt
//!
//! Algebraic optimizer passes for the Quilt polyformalism.
//!
//! Layer 4 of the polyformalism: the 5 opcodes expose algebraic laws
//! the optimizer can use. The substrate is algebra.
//!
//! ## The 5 laws
//!
//! 1. **LINK transitivity** — `a ->[t1] b ->[t2] c` becomes `a ->[t1;t2] c`
//!    when relations compose. The intermediate `b` is kept (other relations
//!    may still require it) but the composed edge is added.
//!
//! 2. **LINK idempotence** — `a ->[t] b` twice becomes `a ->[t] b` once.
//!
//! 3. **VIEW purity** — a VIEW of an immutable cell is pure. The optimizer
//!    counts these; the runtime can memoize.
//!
//! 4. **BIND elision** — a cell never VIEWed, never LINKed-to, and never
//!    having effects can be dropped entirely.
//!
//! 5. **EFFECT fusion** — two effects on the same cell compose into one:
//!    forward = `f2;f1`, inverse = `i1;i2` (reverse order).
//!
//! ## Example
//!
//! ```
//! use quilt_opt::{Graph, optimize};
//!
//! let mut g = Graph::new();
//! g.bind("a", Some("1"), true);
//! g.bind("b", Some("2"), true);
//! g.bind("unused", Some("x"), true); // will be elided
//! g.link("a", "b", "depends_on");
//! g.link("a", "b", "depends_on"); // duplicate (idempotence)
//!
//! let result = optimize(&mut g);
//! assert_eq!(result.passes.idempotence_removed, 1);
//! assert_eq!(result.passes.elision_removed, 1);
//! ```

use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Cell graph
// ---------------------------------------------------------------------------

/// A cell in the optimization graph.
#[derive(Debug, Clone)]
pub struct Cell {
    /// The cell name.
    pub name: String,
    /// The cell's value (None = no payload).
    pub value: Option<String>,
    /// Whether the cell is immutable.
    pub immutable: bool,
    /// Outgoing links: (target, relation).
    pub links: Vec<(String, String)>,
    /// Effects: (forward_name, inverse_name).
    pub effects: Vec<(String, String)>,
    /// Cells that VIEW this cell.
    pub viewed_by: HashSet<String>,
    /// Cells that LINK to this cell.
    pub linked_from: HashSet<String>,
}

impl Cell {
    fn new(name: &str, value: Option<&str>, immutable: bool) -> Self {
        Self {
            name: name.to_string(),
            value: value.map(|s| s.to_string()),
            immutable,
            links: Vec::new(),
            effects: Vec::new(),
            viewed_by: HashSet::new(),
            linked_from: HashSet::new(),
        }
    }
}

/// A cell graph that the optimizer operates on.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    /// All cells by name.
    pub cells: std::collections::HashMap<String, Cell>,
}

impl Graph {
    /// Create an empty graph.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a BIND declaration. Returns a mutable reference to the new cell.
    pub fn bind(&mut self, name: &str, value: Option<&str>, immutable: bool) -> &mut Cell {
        self.cells
            .insert(name.to_string(), Cell::new(name, value, immutable));
        self.cells.get_mut(name).unwrap()
    }

    /// Add a LINK declaration. Creates empty cells for missing endpoints.
    pub fn link(&mut self, a: &str, b: &str, relation: &str) {
        if !self.cells.contains_key(a) {
            self.bind(a, None, true);
        }
        if !self.cells.contains_key(b) {
            self.bind(b, None, true);
        }
        self.cells
            .get_mut(a)
            .unwrap()
            .links
            .push((b.to_string(), relation.to_string()));
        self.cells
            .get_mut(b)
            .unwrap()
            .linked_from
            .insert(a.to_string());
    }

    /// Add an EFFECT declaration. Creates an empty cell if missing.
    pub fn effect(&mut self, target: &str, forward: &str, inverse: &str) {
        if !self.cells.contains_key(target) {
            self.bind(target, None, true);
        }
        self.cells
            .get_mut(target)
            .unwrap()
            .effects
            .push((forward.to_string(), inverse.to_string()));
    }

    /// Add a VIEW declaration. Creates an empty cell if missing.
    pub fn view(&mut self, target: &str, viewer: &str) {
        if !self.cells.contains_key(target) {
            self.bind(target, None, true);
        }
        self.cells
            .get_mut(target)
            .unwrap()
            .viewed_by
            .insert(viewer.to_string());
    }

    /// Number of cells.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Total number of links across all cells.
    pub fn link_count(&self) -> usize {
        self.cells.values().map(|c| c.links.len()).sum()
    }

    /// Total number of effects across all cells.
    pub fn effect_count(&self) -> usize {
        self.cells.values().map(|c| c.effects.len()).sum()
    }

    /// Total number of views across all cells.
    pub fn view_count(&self) -> usize {
        self.cells.values().map(|c| c.viewed_by.len()).sum()
    }
}

// ---------------------------------------------------------------------------
// Optimization report
// ---------------------------------------------------------------------------

/// Statistics before and after optimization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    /// Number of cells.
    pub n_cells: usize,
    /// Number of links.
    pub n_links: usize,
    /// Number of effects.
    pub n_effects: usize,
    /// Number of views.
    pub n_views: usize,
}

/// What each pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassReport {
    /// Links added by transitivity.
    pub transitivity_added: usize,
    /// Links removed by idempotence.
    pub idempotence_removed: usize,
    /// Immutable cells with viewers (cacheable).
    pub purity_count: usize,
    /// Effects fused into composed form.
    pub fusion_count: usize,
    /// Cells elided as unused.
    pub elision_removed: usize,
}

/// The full optimization result.
#[derive(Debug, Clone)]
pub struct OptimizeResult {
    /// Graph stats before optimization.
    pub before: Stats,
    /// Graph stats after optimization.
    pub after: Stats,
    /// What each pass did.
    pub passes: PassReport,
}

// ---------------------------------------------------------------------------
// The 5 optimizer passes
// ---------------------------------------------------------------------------

/// Law 1: LINK transitivity.
///
/// `a ->[t1] b ->[t2] c` becomes `a ->[t1;t2] c`. The intermediate `b`
/// is still kept (other relations may still require it) but the composed
/// edge is added. Returns the number of new transitive links.
pub fn link_transitivity(g: &mut Graph) -> usize {
    // Snapshot the current graph structure for composition analysis.
    let snapshot: Vec<(String, Vec<(String, String)>)> = g
        .cells
        .iter()
        .map(|(name, cell)| (name.clone(), cell.links.clone()))
        .collect();
    let link_map: std::collections::HashMap<String, Vec<(String, String)>> =
        snapshot.into_iter().collect();

    let mut new_links: Vec<(String, String, String)> = Vec::new();
    let mut pending: HashSet<(String, String, String)> = HashSet::new();

    for (src, links) in &link_map {
        for (tgt, rel) in links {
            // If tgt has its own links, compose.
            if let Some(next_links) = link_map.get(tgt) {
                for (next_tgt, next_rel) in next_links {
                    if next_tgt == src {
                        continue; // avoid trivially cyclic
                    }
                    let composed = format!("{rel};{next_rel}");
                    let key = (src.clone(), next_tgt.clone(), composed.clone());
                    // Check this composed link doesn't already exist in the
                    // graph or in the pending additions.
                    let already_in_graph = g.cells.get(src).map_or(false, |cell| {
                        cell.links.iter().any(|(t, r)| t == next_tgt && r == &composed)
                    });
                    if !already_in_graph && !pending.contains(&key) {
                        pending.insert(key);
                        new_links.push((src.clone(), next_tgt.clone(), composed));
                    }
                }
            }
        }
    }

    let added = new_links.len();
    for (src, tgt, rel) in new_links {
        if let Some(cell) = g.cells.get_mut(&src) {
            cell.links.push((tgt.clone(), rel));
        }
        if let Some(cell) = g.cells.get_mut(&tgt) {
            cell.linked_from.insert(src);
        }
    }
    added
}

/// Law 2: LINK idempotence.
///
/// `a ->[t] b` twice becomes `a ->[t] b` once. Returns the number of
/// duplicates removed.
pub fn link_idempotence(g: &mut Graph) -> usize {
    let mut removed = 0;
    for cell in g.cells.values_mut() {
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut unique: Vec<(String, String)> = Vec::new();
        for (tgt, rel) in &cell.links {
            let key = (tgt.clone(), rel.clone());
            if seen.contains(&key) {
                removed += 1;
                continue;
            }
            seen.insert(key);
            unique.push((tgt.clone(), rel.clone()));
        }
        cell.links = unique;
    }
    removed
}

/// Law 3: VIEW purity.
///
/// A VIEW of an immutable cell is pure. The optimizer counts these;
/// the runtime can memoize. Returns the number of pure views found.
pub fn view_purity(g: &Graph) -> usize {
    g.cells
        .values()
        .filter(|c| c.immutable && !c.viewed_by.is_empty())
        .count()
}

/// Law 4: BIND elision.
///
/// A cell never VIEWed, never LINKed-to, never having effects, and
/// immutable can be dropped. Returns the number of cells elided.
pub fn bind_elision(g: &mut Graph) -> usize {
    let to_remove: Vec<String> = g
        .cells
        .iter()
        .filter(|(_, cell)| {
            let used = !cell.links.is_empty()
                || !cell.viewed_by.is_empty()
                || !cell.linked_from.is_empty()
                || !cell.effects.is_empty()
                || !cell.immutable;
            !used
        })
        .map(|(name, _)| name.clone())
        .collect();

    for name in &to_remove {
        g.cells.remove(name);
    }
    to_remove.len()
}

/// Law 5: EFFECT fusion.
///
/// Two effects on the same cell compose into one:
/// forward = `f2;f1`, inverse = `i1;i2` (reverse order).
/// Returns the number of effect sets fused.
pub fn effect_fusion(g: &mut Graph) -> usize {
    let mut fused = 0;
    for cell in g.cells.values_mut() {
        if cell.effects.len() >= 2 {
            let fwd_names: Vec<&str> = cell.effects.iter().map(|(f, _)| f.as_str()).collect();
            let inv_names: Vec<&str> = cell
                .effects
                .iter()
                .rev()
                .map(|(_, i)| i.as_str())
                .collect();
            let fused_fwd = format!("compose_{}", fwd_names.join("_"));
            let fused_inv = format!("compose_{}", inv_names.join("_"));
            cell.effects = vec![(fused_fwd, fused_inv)];
            fused += 1;
        }
    }
    fused
}

// ---------------------------------------------------------------------------
// The full optimizer
// ---------------------------------------------------------------------------

fn snapshot_stats(g: &Graph) -> Stats {
    Stats {
        n_cells: g.cell_count(),
        n_links: g.link_count(),
        n_effects: g.effect_count(),
        n_views: g.view_count(),
    }
}

/// Run all 5 optimization passes. Returns before/after stats and pass details.
///
/// Pass order matters:
/// 1. Transitivity (adds composed links — do this first so idempotence
///    can clean up any duplicates it creates)
/// 2. Idempotence (removes duplicates)
/// 3. Purity (counts cacheable views — informational)
/// 4. Fusion (composes effects)
/// 5. Elision (drops unused cells — do this last so earlier passes
///    have seen all the cells)
pub fn optimize(g: &mut Graph) -> OptimizeResult {
    let before = snapshot_stats(g);

    let transitivity_added = link_transitivity(g);
    let idempotence_removed = link_idempotence(g);
    let purity_count = view_purity(g);
    let fusion_count = effect_fusion(g);
    let elision_removed = bind_elision(g);

    let after = snapshot_stats(g);

    OptimizeResult {
        before,
        after,
        passes: PassReport {
            transitivity_added,
            idempotence_removed,
            purity_count,
            fusion_count,
            elision_removed,
        },
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_and_link() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true);
        g.bind("b", Some("2"), true);
        g.link("a", "b", "depends_on");
        assert_eq!(g.cell_count(), 2);
        assert_eq!(g.link_count(), 1);
    }

    #[test]
    fn link_creates_missing_cells() {
        let mut g = Graph::new();
        g.link("ghost_a", "ghost_b", "depends_on");
        assert_eq!(g.cell_count(), 2);
    }

    #[test]
    fn transitivity_composes() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true);
        g.bind("b", Some("2"), true);
        g.bind("c", Some("3"), true);
        g.link("a", "b", "depends_on");
        g.link("b", "c", "depends_on");
        let added = link_transitivity(&mut g);
        assert_eq!(added, 1); // a ->[depends_on;depends_on] c
        assert_eq!(g.link_count(), 3); // 2 original + 1 composed
    }

    #[test]
    fn transitivity_no_self_loop() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true);
        g.bind("b", Some("2"), true);
        g.link("a", "b", "depends_on");
        g.link("b", "a", "depends_on"); // b -> a
        let added = link_transitivity(&mut g);
        // Should NOT add a->[...]a (self-loop)
        let cell_a = g.cells.get("a").unwrap();
        assert!(!cell_a.links.iter().any(|(t, _)| t == "a"));
        // But it should add b->[...]b? No — the check is next_tgt == src, so
        // for a -> b -> a, next_tgt("a") == src("a"), skip. Correct.
        let _ = added;
    }

    #[test]
    fn idempotence_removes_duplicates() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true);
        g.bind("b", Some("2"), true);
        g.link("a", "b", "depends_on");
        g.link("a", "b", "depends_on"); // duplicate
        let removed = link_idempotence(&mut g);
        assert_eq!(removed, 1);
        assert_eq!(g.link_count(), 1);
    }

    #[test]
    fn purity_counts_immutable_viewed() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true); // immutable, will be viewed
        g.bind("b", Some("2"), false); // mutable, will be viewed
        g.view("a", "viewer1");
        g.view("b", "viewer2");
        let n = view_purity(&g);
        assert_eq!(n, 1); // only "a" is immutable AND viewed
    }

    #[test]
    fn elision_drops_unused() {
        let mut g = Graph::new();
        g.bind("used", Some("1"), true);
        g.bind("unused", Some("x"), true);
        g.view("used", "viewer");
        let removed = bind_elision(&mut g);
        assert_eq!(removed, 1);
        assert_eq!(g.cell_count(), 1);
        assert!(g.cells.contains_key("used"));
    }

    #[test]
    fn elision_keeps_mutable() {
        let mut g = Graph::new();
        g.bind("mutable_cell", Some("x"), false); // mutable, no viewers/links
        let removed = bind_elision(&mut g);
        assert_eq!(removed, 0); // kept because mutable
    }

    #[test]
    fn elision_keeps_linked() {
        let mut g = Graph::new();
        g.bind("a", None, true);
        g.bind("b", None, true);
        g.link("a", "b", "depends_on");
        // Neither a nor b is viewed, but a has outgoing links and b is linked_from
        let removed = bind_elision(&mut g);
        assert_eq!(removed, 0);
    }

    #[test]
    fn fusion_composes_effects() {
        let mut g = Graph::new();
        g.bind("x", None, true);
        g.effect("x", "inc", "dec");
        g.effect("x", "double", "halve");
        g.effect("x", "square", "sqrt");
        let fused = effect_fusion(&mut g);
        assert_eq!(fused, 1); // one cell had 3 effects, fused into 1
        let cell = g.cells.get("x").unwrap();
        assert_eq!(cell.effects.len(), 1);
        let (fwd, inv) = &cell.effects[0];
        assert!(fwd.starts_with("compose_"));
        assert!(fwd.contains("inc"));
        assert!(fwd.contains("double"));
        assert!(fwd.contains("square"));
        // inverse should be in reverse order
        assert!(inv.contains("sqrt"));
    }

    #[test]
    fn optimize_full_pipeline() {
        let mut g = Graph::new();
        g.bind("a", Some("1"), true);
        g.bind("b", Some("2"), true);
        g.bind("c", Some("3"), true);
        g.bind("unused", Some("x"), true); // will be elided

        g.link("a", "b", "depends_on");
        g.link("a", "b", "depends_on"); // duplicate
        g.link("b", "c", "depends_on");

        g.view("a", "viewer");

        g.effect("c", "inc", "dec");
        g.effect("c", "double", "halve");

        let result = optimize(&mut g);

        assert_eq!(result.passes.idempotence_removed, 1);
        assert_eq!(result.passes.transitivity_added, 1); // a ->[...] c
        assert_eq!(result.passes.elision_removed, 1); // "unused"
        assert_eq!(result.passes.fusion_count, 1); // c's 2 effects fused
        assert_eq!(result.passes.purity_count, 1); // "a" is immutable+viewed

        // After: a, b, c remain (unused elided)
        assert_eq!(result.after.n_cells, 3);
        // Links: a->b, b->c, a->[composed]c = 3
        assert_eq!(result.after.n_links, 3);
        // Effects: c's 2 effects fused to 1
        assert_eq!(result.after.n_effects, 1);
    }

    #[test]
    fn optimize_empty_graph() {
        let mut g = Graph::new();
        let result = optimize(&mut g);
        assert_eq!(result.before.n_cells, 0);
        assert_eq!(result.after.n_cells, 0);
        assert_eq!(result.passes.elision_removed, 0);
    }
}
