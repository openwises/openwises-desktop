# Desktop 0.2.12: scoped model capability
The model picker now requires the OpenWises outer launcher to explicitly advertise model selection. Forwarded Codex CLI help alone is not sufficient.
Unsupported nodes show the existing unsupported message, discard a stale explicit Codex choice, and retain default-model launch. Nodes with the supported launcher marker retain selection from their actual seat catalog. Fresh native membership and agent checks remain required.
This release does not upgrade node launchers or make unsupported nodes accept explicit models. Claude mapping and the separate intermittent idle-disconnect investigation are unchanged.
Validation: UI 32 tests, core 37 tests, Mac workspace 120 tests and native workspace compilation passed. The existing GNU-stat-only fixture remains excluded on Mac. Independent source review passed; no entitlement, credential, sync or transport behavior changed.
