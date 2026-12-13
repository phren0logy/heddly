# Astra 6.3 proposal

Editorial summary of the independent memo. This records alternatives, not the final specification.

**Thesis.** Keep one vocabulary across applications. Measure success by how often a person can reopen an original without remembering which application owns it. If searches rarely cross application boundaries, reconsider the product.

**Interaction.** Use two keyboard commands. Confirm the target, toggle suggestions and commit once. Search across sources with positive and negative tags, show availability and review broken links. A temporary basket tags items from different applications together. A working set reopens several results at once. Start with flat labels, allowing slashes.

**Implementation direction.** A per-user Rust service provides a local interface to a CLI and replaceable picker. Store signed, immutable operations beside a rebuildable SQLite index in a single transaction. Use device sequence numbers, track holes and retry missing ranges. Direct peers and encrypted bundles on removable storage exchange the same changes.

**Identity.** Assign stable random IDs. Keep file locations local. Fingerprints suggest matches but cannot distinguish deliberate copies. Preserve URL queries and fragments. Namespaced draft IDs outlive title edits. Items remain discoverable on machines where they cannot open.

**Concurrency.** Remove only the additions already seen. A concurrent add survives. Renames keep memberships, select a deterministic display value and retain alternatives. Combine same-name results while making permanent merges explicit. Hide deleted tags and preserve history.

**Trust.** Confirm a pairing phrase, use separate device keys and a backed-up owner key. Freeze revoked devices at an accepted sequence, rotate keys and quarantine later changes. Preview shared metadata. Keep local-only items private.

**Reasons to reconsider.** Test delayed delivery, backup-only recovery, revocation, history growth and file churn. Prefer explicit folder mappings if rebinding becomes burdensome. Compare CR-SQLite against the same tests. Revisit Automerge for richer shared documents, or adopt a maintained engine if custom replication costs dominate.
