# Fable 5.2 proposal

Editorial summary of the independent memo. This records alternatives, not the final specification.

**Thesis.** One small service owns the relationship between a tag and an item. Apps supply targets. A CLI and keyboard picker provide access. Keep the data model small enough to reason about offline merges.

**Interaction.** Tag the focused item, reopen a project, pass results into shell tools or send an errand to another device. Explore a timed project mode for automatic tagging and temporary tags that expire. Defer a virtual filesystem, teams, mobile, full-text search and AI.

**Implementation direction.** Use signed changes and SQLite as a rebuildable index. Start with immutable encrypted files carried by Syncthing or a USB drive. Defer native networking. Prefer this over the extra dependency of CR-SQLite or the history of a document engine. Test the maintenance and storage assumptions before relying on them.

**Identity.** Use permanent random tag IDs, aliases after rename, slash prefixes and normalized hyphenated names. Try storing a file ID in an extended attribute, with path, size and hash as fallback clues. Check on use and offer repair instead of watching the filesystem. Strip fragments and tracking parameters from URLs. Keep dot-prefixed tags local.

**Concurrency.** Preserve unseen additions. Merge duplicate names automatically under the lower ID. Break rename ties by hybrid clock then device ID. Retain the other label. A concurrent assignment can revive a deleted tag. Consider restoring stale devices from snapshots after 90 days.

**Trust.** Exchange join requests through a folder, compare a short code and wrap a group key for the joining device. Permit peer revocation, rotate keys and use a recovery phrase to settle disputes. Use standard cryptographic libraries. Offer a readable export.

**Reasons to reconsider.** Test ordinary editor saves, copies, Git checkouts and sync tools. Reconsider attribute-based identity above 5% breakage. Check whether a user can pair in a minute and still tags things in week two. Move direct networking forward if folder setup deters use. A multi-user product would require a different trust model.
