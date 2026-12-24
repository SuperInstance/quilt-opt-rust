# quilt-opt

Algebraic optimizer for the [Quilt polyformalism](https://github.com/SuperInstance/quilt-core) —
5 algebraic laws over the 5 opcodes.

Layer 4 of the polyformalism: the 5 opcodes (BIND, LINK, EFFECT, VIEW, TICK)
expose algebraic laws the optimizer can use. The substrate is algebra.

## The 5 laws

1. **LINK transitivity** — `a ->[t1] b ->[t2] c` becomes `a ->[t1;t2] c`
2. **LINK idempotence** — `a ->[t] b` twice becomes `a ->[t] b` once
3. **VIEW purity** — a VIEW of an immutable cell is pure (runtime can memoize)
4. **BIND elision** — a cell never VIEWed, never LINKed-to, never effectful → dropped
5. **EFFECT fusion** — two effects on the same cell compose into `f2;f1` (forward), `i1;i2` (inverse)

## Usage

```rust
use quilt_opt::{Graph, optimize};

let mut g = Graph::new();
g.bind("a", Some("1"), true);
g.bind("b", Some("2"), true);
g.bind("unused", Some("x"), true); // will be elided
g.link("a", "b", "depends_on");
g.link("a", "b", "depends_on"); // duplicate (idempotence)

let result = optimize(&mut g);
assert_eq!(result.passes.idempotence_removed, 1);
assert_eq!(result.passes.elision_removed, 1);
```

## Pass order

Transitivity → Idempotence → Purity → Fusion → Elision

Elision runs last so all earlier passes see the full graph.

## License

MIT
