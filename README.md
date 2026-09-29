# mcREPL JEXE

A small Windows x64 GUI launcher that embeds `mcrepl.jar` and one or more already-compiled `.mcrepl` artifacts. It finds same-user Minecraft JVMs, reuses that process's own Java executable, attaches mcREPL when needed, and toggles every bundled artifact in order. No configured or installed Java is used.

## Build

Place `mcrepl.jar` and the desired `.mcrepl` files in the project root, then build on Windows x64:

```powershell
cargo build --release
```

The default build discovers all root-level `*.mcrepl` files lexically. Inputs can be selected at build time without changing source:

```powershell
$env:MCREPL_PRODUCT_NAME = 'My mcREPL App'
$env:MCREPL_JAR = 'inputs\mcrepl.jar'
$env:MCREPL_ARTIFACTS = 'inputs\first.mcrepl;inputs\second.mcrepl'
$env:MCREPL_ICON = 'assets\alternate.ico'
cargo build --release
```

`MCREPL_ARTIFACTS` is a Windows path list (`;`-separated); its order is execution order. The build uses root-level `icon.ico` by default; `MCREPL_ICON` overrides it. `rc.exe` or `windres.exe` embeds version/product metadata and the chosen icon when available.

For example, to bundle three modules from the project root in an explicit order:

```powershell
$env:MCREPL_ARTIFACTS = 'First.mcrepl;Second.mcrepl;Third.mcrepl'
cargo build --release
```

Unset the override to return to automatic discovery: `Remove-Item Env:MCREPL_ARTIFACTS`.

Embedded inputs must have distinct filenames, ignoring case, even when selected from different directories. Duplicate names are rejected before packaging or extraction.

The embedded JAR and artifacts are ignored by git. They are compiled directly into the EXE and are not runtime sidecars.

Embedded inputs are Brotli-compressed at build time when that makes them smaller. A stored (uncompressed ZIP) mcREPL JAR gives the outer compressor the best result; already-compressed `.mcrepl` bundles keep the Brotli layer only when it still saves space. Extraction verifies the original size and SHA-256 before the files are used.

## Runtime behavior

- No match: shows **Waiting for Minecraft…** and polls every 1.5 seconds.
- One likely match: selects it automatically.
- Several matches: presents a compact native list with PID, Java path, and confidence.
- A selected JVM that is still loading Minecraft remains selected and is retried until its
  client/server target identity becomes ready or the process exits.
- Each launch toggles the bundled REPLs: absent REPLs are installed and installed REPLs are uninstalled.
- Diagnostics are hidden until expanded. Child processes have hidden windows and captured output; the latest result is also written to `%LOCALAPPDATA%\mcREPL\apps\last-run.log`.

Files are hash-verified and atomically installed under `%LOCALAPPDATA%\mcREPL\apps\<128-bit-content-hash>`. The compact content address avoids legacy Java 8 attach-option truncation while retaining stable cache identity. Successful attachment state is keyed by exact PID, Windows process creation time, and JAR SHA-256 under `.attach-state`, preventing PID-reuse mistakes and repeat attachment pauses. Remembered attachment is checked with a read-only status request before toggling; a stale endpoint is reattached before any module is submitted. A failed toggle is never replayed except when the CLI explicitly reports that target preparation is still waiting for Minecraft startup.

Discovery uses Toolhelp process enumeration, process image paths, native command-line querying, parent launcher paths, and visible window titles. Strong client/server signatures dominate scoring; Minecraft titles are fallback evidence. Known Gradle and IDE JVM signatures are rejected. Only a selected process whose token matches the current user is invoked.

Elevated targets may deny inspection or attachment. Run the launcher at the same integrity level if diagnostics report access denied.

## Tests

```powershell
cargo test
```

Tests cover Minecraft/Gradle classification, PID reuse identity keys, cache corruption repair, Unicode-safe argument vectors, and exact command ordering.
