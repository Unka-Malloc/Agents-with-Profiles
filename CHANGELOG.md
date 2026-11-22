# Changelog

## Unreleased

- `CooldownBook` drives differentiated profile fallback from A4AA's
  structured refusal taxonomy: a classified `AdapterError`
  (`failure_class` / `retry_after_ms`) recorded against a candidate parks
  its profile so `book.resolve_chain` walks the binding's fallback
  instead. `rate_limited` and `model_overloaded` park for the provider's
  printed delay (clamped `[1s, 24h]`) or a 60s transient window;
  `quota_exhausted` for the provider delay, the profile's `retry` wakeup,
  or five minutes; `auth_expired` parks until `book.clear()` since
  credentials heal by refresh, not waiting. Unclassified failures park
  nothing, and the stable `agent_quota_exhausted`/`agent_auth_required`
  codes still classify when the structured class is absent. `a4aa` is
  resolved from the sibling checkout through `[patch.crates-io]` while
  its 0.5.2 release — the first carrying the taxonomy — is unpublished.
- Reservation state is now scoped to the logical turn instead of an
  agent-wide flag: each `VirtualSession` owns a reservation slot the turn
  driver swaps per turn, so concurrent sessions can no longer overwrite
  one another's `BeforeTurn` verdict. The hook runs at most once per turn —
  a granted reservation carries across a pre-dispatch lane or model
  fallback without re-booking, and a refusal of any effect class
  propagates before either fallback decision can invoke the hook again.
- Dispatch evidence is now transport-backed rather than `Sent`-record
  intent: the wire journal tracks which frame the rpc writer attempted
  last, so a `writer_failed` report on the prompt's own write is a
  confirmed undelivered dispatch that may fall back, while a `Sent` frame
  whose write never failed stays uncertain. Inbound notifications are
  attributed to the turn at wire receipt — before the lane's delivery task
  can lag behind a racing generic error — with envelope `method_field`,
  `data_field` and response discrimination honored; stream text at the
  lane's `text_path` and usage at its configured `usage_path` count as
  billable evidence alongside the conventional usage carriers.
- Malformed dotted secret selectors now fail closed: `"a"junk.b`, an
  unclosed quote, an empty segment or a quote inside a bare segment no
  longer resolve a nearby real key — every segment must parse completely.
- The lane-fallback dispatch check no longer probes the failed rpc session
  with a real prompt: an empty probe bypassed the `BeforeTurn` reservation
  hook and could dispatch a paid turn on a healthy peer. Dispatch is now
  read off the wire itself — the transport observer sees the prompt frame
  go out — and a `BeforeTurn` refusal propagates before another lane is
  invoked, so a reservation can never be booked twice for one turn. Events
  a lane queued outside the active turn (session-open markers, dead-lane
  leftovers) relay to the caller without suppressing the next lane, and a
  generic lane error is replayed only when the turn produced no streamed
  text or billable usage — bookkeeping-only notifications still allow
  fallback.
- `FileSecret` TOML/YAML resolution matches the exact dotted path inside its
  declared table; a missing path no longer borrows a same-named leaf from
  another entry. Inline comments are stripped quote-aware, so a quoted value
  containing `#` is preserved.
- A prompt-stage `AdapterError` with `uncertainEffect` is no longer replayed
  on another model or lane, because the first attempt may already have
  produced billed output. A CLI error outcome that produced output or usage
  is returned instead of being discarded by an alternate lane.
- Availability window `HH:MM` bounds now require exactly two ASCII digits
  per field, and `23:59` is minute 1439 — the exclusive `to` bound — rather
  than an alias for `24:00`; `24:00` remains the explicit end-of-day
  spelling. A shape like `9:00` or `09:0` now rejects the document at load
  instead of silently widening the window. Deterministic coverage also pins
  cooldown-expiry recovery (long quota vs short `retryAfterMs`), consecutive
  refusal degradation, wrapped-midnight day attribution, zero-span bounds
  and DST transitions against explicit instants.
- Per-adapter Cargo features: `default-features = false, features = ["codex"]`
  builds `a4aa` plus `a4aa-codex` only; `dialects` enables all seventeen
  adapters and `presets` enables the six whose cards it launches. `awp
  materialize` and `awp::dialects` resolve only compiled-in adapters.
- `awp::detect_agents()` probes the machine against every compiled-in
  adapter's `detect` surface — `PATH` binaries, OS-gated
  `binary_dirs`, configuration files, prior-use markers and OS-gated
  application bundles — and returns one `Detection` per card carrying the
  resolved executable, the marker paths that exist and the binary-name
  set a host joins onto `command.program` basenames. What exists on a
  machine is a runtime fact, never an install-time assumption.
- `Registry::select` honors the same gates as `resolve_chain`: candidates
  gated by availability windows or retirement no longer answer, a strict
  binding skips candidates that cannot seal their session surface, and an
  empty chain fails with `binding_chain_expired` instead of returning the
  bound profile unchecked.
- Malformed availability `windows` — a `days` value outside `*` or the
  `mon`–`sun` vocabulary, an unresolvable `timezone`, or a malformed
  `HH:MM` bound — reject the document at load (`binding_availability_malformed`)
  instead of silently never covering. The same rule binds `windows` on
  profiles: malformed model windows reject at load
  (`profile_windows_malformed`), including profiles built through the
  public `Profile::from_patch` path.
- `awp::detect_agents()` resolves Windows launchables through `PATHEXT`:
  a bare `PATH` or install-directory name also tries each `PATHEXT`
  extension in order, so a `tool.cmd` or `tool.exe` shim counts as a
  `PATH` hit instead of reporting the agent absent. `PATHEXT` is read
  from the environment with the cmd.exe default set as fallback; Unix
  resolution is unchanged.
- The generated release train was removed. `docs/releasing.md` records the
  manual `cargo publish` path for this single package instead of the former
  `verify.yml`/`publish.yml` OIDC train and its lock file.

## 0.2.0

Built on A4AA 0.4.x (developed against 0.4.0; published lockfile resolves 0.4.1).

- Optional profile `stateScope`: absent means fully parallel sessions;
  `project` serializes within one project; `global` single-flights the
  profile. Carried as advisory for hosts; omitted from the document when
  unset.
- Canonical headless-agent presets (`codex`, `cursor`, `dsh`, `hermes`,
  `opencode`, `pi`): verified program, spawn argv, and required env
  resolution as structs. Every preset materializes the card's full
  capability-ordered lane chain; `dsh` is SDK-primary (`dsh --profile sdk`)
  with the ACP profile as its ordered alternate.
- `availability` on binding candidates: `notBefore`/`notAfter` bounds (RFC
  3339 or `YYYY-MM-DD` at 00:00 UTC) make time-limited lanes — vendor promo
  windows — expire semantically at resolution instead of failing per
  request or needing scheduled removal. Bounds live on the binding's
  primary and on full-form fallback entries; absent means unbounded and a
  malformed bound rejects the document at load.
- Strict bindings: `strict` on a binding seals the resolved session surface
  at resolution time; ambient-surface argv (`--skill`, `--prompt-template`,
  `-e`/`--extension`, including equals-form) a sealed agent cannot honor
  refuses the binding instead of silently widening the session.
- Registry-level `secrets` recipes: named references resolve credential
  values from the host environment at spawn; documents never carry the
  secret itself.
- Environment fidelity: specs resolve the user's real environment — an
  agent never launches on an empty or minimal environment.
- Quota refusals route through the profile's model chain: an
  `agent_quota_exhausted` on A4AA 0.3.0+ advances the serving profile's
  model list before the binding falls through to its next candidate.
- Release train: the two-file verify/publish split lands — `verify.yml`
  certifies a candidate under a read-only token and records the release
  inputs as a data artifact; `publish.yml` holds the OIDC job and replays
  only the bound result.

## 0.1.0

Initial registry release, built on A4AA 0.2.0.

- Define named, revisioned profiles and role bindings over A4AA agent specs.
- Resolve layered registry documents atomically and reject unknown references.
- Compose profile instructions and binding context into virtual agents.
- Apply model and reasoning defaults at the session or turn phase supported
  by the adapter. Explicit session configuration takes precedence over profile
  defaults; unsupported selections fail before paid turn work starts.
- Apply mode and permission presets through A4AA session configuration.
- Keep first-turn guidance pending when an initial attempt is cancelled,
  including cancellation before the prompt is dispatched.
- Provide the `awp` CLI for validation, resolution, profiled execution, and
  adapter-specific mechanism plans. Library consumers can disable the default
  `dialects` feature to include only their chosen adapter.
- Serialize profile composition with turn submission so concurrent first turns
  do not duplicate standing guidance.
- Retain turn and guidance ownership when a caller drops its waiting future;
  shared session references can still close active work.
