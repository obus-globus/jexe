# mcREPL JEXE

A small Windows x64 GUI launcher that embeds `mcrepl.jar` and one or more `.mcrepl` bundles. It finds a running Minecraft JVM that belongs to the current user, attaches mcREPL to it with that game's own Java executable, and toggles every bundled REPL in order. The game's Java is the only Java it uses.

## Requirements

- Rust 1.82 or newer (`rust-version` in `Cargo.toml`)
- Windows x64

## Inputs

The build embeds the files in the `inputs/` directory:

- `inputs/mcrepl.jar`: the mcREPL CLI, from the [mcREPL releases](https://github.com/obus-globus/mcrepl/releases). Each release also lists the jar's SHA-256 and its license texts as assets.
- `inputs/*.mcrepl`: one or more REPL bundles, embedded in name order. A bundle is built from a REPL source with `java -jar mcrepl.jar build Repl.java`; see the mcREPL README.

`cargo build` and `cargo test` both need these inputs, because the embedded files are generated at build time. The build reruns input discovery when files are added to or removed from `inputs/`. `.gitignore` excludes `/inputs/`, `*.jar` and `*.mcrepl`, so the inputs stay out of the repository.

## Build

```powershell
cargo build --release
```

Inputs can be chosen at build time without changing source:

```powershell
$env:MCREPL_PRODUCT_NAME = "My mcREPL App"
$env:MCREPL_JAR = "C:\mcrepl\mcrepl.jar"
$env:MCREPL_ARTIFACTS = "C:\mcrepl\first.mcrepl;C:\mcrepl\second.mcrepl"
$env:MCREPL_ICON = "assets\alternate.ico"
cargo build --release
```

`MCREPL_ARTIFACTS` is a `;`-separated path list; its order is execution order. Relative paths are resolved against the project root. `MCREPL_PRODUCT_NAME` sets the window title and the EXE's product name; the default is `mcREPL JEXE`. The build uses the root-level `icon.ico` by default; `MCREPL_ICON` overrides it.

For example, to bundle three modules in an explicit order:

```powershell
$env:MCREPL_ARTIFACTS = "inputs\First.mcrepl;inputs\Second.mcrepl;inputs\Third.mcrepl"
cargo build --release
```

Unset the override to return to automatic discovery: `Remove-Item Env:MCREPL_ARTIFACTS`.

Embedded inputs must have distinct filenames, ignoring case, even when selected from different directories. Duplicate names are rejected before packaging or extraction.

The embedded files are compiled directly into the EXE. They are Brotli-compressed at build time when that makes them smaller. A stored (uncompressed ZIP) mcREPL JAR gives the compressor the best result; already-compressed `.mcrepl` bundles keep the Brotli layer only when it still saves space. Extraction verifies the original size and SHA-256 before the files are used.

### Windows resources

The build embeds the icon, version information taken from the `Cargo.toml` version, and a manifest that declares the EXE per-monitor DPI aware. It compiles them with `rc.exe`, found on `PATH` or in the newest installed Windows 10/11 SDK, and also accepts `windres.exe`.

## Runtime behavior

- No match: shows **Waiting for Minecraft…** and polls every 1.5 seconds.
- One likely match: selects it automatically and starts the run.
- Several matches: presents a compact native list with PID, Java path, and confidence, plus a Run button.
- A selected JVM that is still loading Minecraft remains selected and is retried until its client/server target identity becomes ready or the process exits.
- Each run toggles every bundled REPL in order: an absent REPL is installed, an installed REPL is uninstalled, and a one-shot REPL runs.
- If a module fails, the launcher toggles back the resident modules it already changed in that run, so a run applies every module or leaves the game as it found it. One-shot REPLs simply run again on the next launch.
- After a failure, the window shows the process list and a Run button to retry.
- After success, the window closes after one second.
- Diagnostics are hidden until expanded with the **i** in the status row. Child processes have hidden windows and captured output; the latest result is also written to `%LOCALAPPDATA%\mcREPL\apps\last-run.log`.

Files are hash-verified and atomically installed under `%LOCALAPPDATA%\mcREPL\apps\<128-bit-content-hash>`. The short directory name keeps the agent path within the length that Java 8's attach mechanism accepts while giving the cache a stable identity. A successful attachment is recorded under `.attach-state`, keyed by PID, Windows process creation time, and JAR SHA-256, so a new process that receives the same PID starts fresh and an attached game is attached once. A remembered attachment is checked with a read-only `info` request before toggling; a stale one is reattached before any module is submitted. A toggle is retried only when the mcREPL CLI reports that the game is still starting; the launcher then waits 1.5 seconds and tries again.

Discovery enumerates processes, reads their image paths and command lines, looks up the parent launcher's path, and collects visible window titles. Only `java.exe` and `javaw.exe` processes are considered, and a JVM is rejected when its command line contains `org.gradle.launcher.daemon`, `gradledaemon`, `idea_rt.jar` or `org.jetbrains`. Strong client and server signatures (`net.minecraft.client.main`, `net.minecraft.server`, `minecraft_server`, `server.jar`) dominate scoring; game directory arguments, Forge, Fabric, NeoForge and ModLauncher class names, a launcher parent process, and a Minecraft window title add smaller amounts. Only processes owned by the current user are listed, and the selected process is re-checked before each step.

## Tests

```powershell
cargo test
```

The tests cover process classification (a client and a headless server match; a Gradle daemon and unrelated Java do not; a Minecraft window title alone is enough), PID-reuse identity keys, duplicate-name rejection before any file is created, repair of corrupted cache content, the length of the cache directory name, the exact argument vectors for `attach`, `info` and `toggle` with Unicode and spaces in paths, the distinction between resident toggles and one-shot runs, retrying only on the CLI's not-ready report, and extraction of the embedded payloads to their original hashes.

## License

jexe is licensed under the MIT License; see `LICENSE`. The embedded `mcrepl.jar` is MIT and contains ASM (BSD-3-Clause) and jattach (Apache-2.0). Anyone distributing built EXEs passes those license texts along; they are available as mcREPL release assets.
