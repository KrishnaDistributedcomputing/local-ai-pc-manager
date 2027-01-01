# Lessons register

Incidents and invariants that now have automated checks. Add a row when a review or bug shows a gap that must not return.

| Incident | Invariant | Check ID | File | Local command | Rejected case | Allowed case |
| --- | --- | --- | --- | --- | --- | --- |
| README still sold GPU Trainer after v0.12.0 removal | User-facing docs must not advertise removed features as current | `gpu-trainer-removed` | `tools/check_docs.py` | `python3 tools/check_docs.py` | README contains "supervise a GPU training job" | README mentions "GPU usage and temperature" only |
| FEATURE_MAP said 60 children / 12 levels; code uses 30 / 6 | FEATURE_MAP disk caps must match `diskuse.rs` constants | `disk-children`, `disk-depth` | `tools/check_docs.py` | `python3 tools/check_docs.py` | FEATURE_MAP claims 60 children | FEATURE_MAP claims 30 children and 6 levels |
| HELP listed only `WindowsToolbox/` credentials | Uninstall docs must name every Credential Manager prefix the app writes | `cred-procwell` | `tools/check_docs.py` | `python3 tools/check_docs.py` | HELP omits `Procwell/virustotal-api-key` | HELP documents both prefixes |
| Disk sunburst passed `top=0` to every child | Chart click index must equal the child index used for navigation and actions | `sunburst_click_on_second_child_returns_index_one_not_zero` | `src/disk_actions.rs` | `cargo test sunburst_click_on_second` | All sunburst tops are 0 | Second segment has `top == 1` |
| Recycle on aggregate "N files" / "Other" rows | Filesystem actions require a concrete path; summaries are not targets | `aggregates_and_empty_paths_cannot_be_acted_on` | `src/disk_actions.rs` | `cargo test aggregates_and_empty` | Empty-path summary returns `Ok` target | `target_for` returns `Refuse::Aggregate` |
| Shared `Detail` / MCP path could leak command lines | Command lines live only in `LocalCommandLine`, never on `Detail` or exports | `detail_type_has_no_cmdline_field`, MCP snapshot tests | `src/cmdline.rs`, `src/mcp/tests.rs` | `cargo test cmdline::` / `cargo test snapshot_is_redacted` | `Detail` debug text contains command fields | Export scanner finds no `command_line` field |
| Agent flagged-tasks text included full action strings | AI tool text may include program path and flag reason, not arguments | (manual + prompt preview) | `src/agent_tools.rs` | Preview Weekly security review prompt | Prompt contains unique arg marker | Prompt contains program path only |

When a check is advisory only, say so and name the owner of the manual steps.
