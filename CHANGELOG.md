# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-24

### Added

- Initial crates.io release.
- Graph type with BIND/LINK/EFFECT/VIEW declarations.
- 5 optimizer passes: link transitivity, link idempotence, view purity,
  bind elision, effect fusion.
- Full `optimize()` pipeline with before/after stats and per-pass report.
- 12 unit tests + 1 doctest.

[0.1.0]: https://github.com/SuperInstance/quilt-opt-rust/releases/tag/v0.1.0
