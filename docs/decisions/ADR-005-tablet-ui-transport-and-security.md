# ADR-005: Tablet UI, transport and security

Status: Accepted. The packaging choice is pending a physical device run.

## Context

The first target for daily use includes a tablet. A separate native UI stack
would double the UI work before the engine is proven.

## Decision

### No React Native or UniFFI for Genesis

G1 and G2 use the Rust core, the CLI and a same-origin TypeScript web UI served
by `ekifo serve`.

### Localhost trust boundary

- Bind `127.0.0.1` on an ephemeral port only.
- Require exact `Host` and `Origin` matches.
- Send no permissive CORS headers.
- Require a bearer token, bootstrapped through the URL fragment so that it is
  not sent in the request line. The page removes the fragment after reading it.
- Serve a strict Content Security Policy.
- Bound every response in size.

### Screens

Three workspaces and one Inspector Drawer:

1. Bridge Radar
2. World, as graph, list or grid
3. Chronicle, a time-scrubbing diff

The Inspector Drawer shows one item's assertions and provenance from any
workspace. A Twin view is deferred.

### Provenance grammar

Provenance is always shown through two visual channels together, such as color
plus shape, line style or text, so that no distinction rests on color alone. The
four Resolution axes (ADR-002: `value`, `freshness`, `source_health`,
`epistemic_kind`) stay distinguishable from one another.

### Touch and offline rules

- Every interaction works by touch. Nothing is available on hover only.
- When the UI cannot reach the server, it says so, marks what it shows as
  possibly out of date and does not accept writes as if they had succeeded.

## Physical MatePad Pro Packaging Spike (Pending Device Run)

Nothing in this section has been run on a device yet.

Candidates:

1. Tauri v2 Android (first choice).
2. A thin Kotlin WebView shell using `WebViewAssetLoader` and AndroidX WebKit,
   with a supervised Rust worker built as an NDK position-independent
   executable.

| Check | Pass condition | Tauri v2 | Kotlin shell |
| --- | --- | --- | --- |
| Install | The package installs on the tablet | Not run | Not run |
| Launch | Cold start reaches the UI without error | Not run | Not run |
| Offline reload | With networking off, a reload renders the UI and local data | Not run | Not run |
| IPC | A read and a write round-trip between UI and Rust | Not run | Not run |
| Rotation | Rotating keeps state and layout usable | Not run | Not run |
| Force-stop | After a force-stop and relaunch, committed writes are present | Not run | Not run |

Rule: take the first choice if it passes all six checks. Otherwise take the shell
if it passes all six. If neither does, write a new record.

A packaged app may not use the HTTP transport above. Whatever it uses must give
no other app on the device access to the world, and is to be recorded here or in
a superseding record when the spike is run.

## Consequences

- One UI codebase for desktop and tablet.
- Tablet packaging stays a known open risk until the table is filled in.
