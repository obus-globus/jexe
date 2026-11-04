# jexe

jexe turns a set of [mcREPL](https://github.com/obus-globus/mcrepl) bundles into a single Windows
EXE. Someone who has never heard of mcREPL double-clicks it while Minecraft is running, and the
REPLs inside it are installed into the game. Double-clicking it again takes them out.

The EXE embeds `mcrepl.jar` and one or more `.mcrepl` bundles. When run, it finds a Minecraft JVM
that belongs to the current user, attaches mcREPL to it using that game's own Java, and toggles
every bundled REPL in order. It needs no Java of its own and installs nothing.

## What the user sees

- **No Minecraft running:** the window says *Waiting for Minecraft…* and checks again every
  1.5 seconds.
- **One likely match:** it is selected and the run starts right away.
- **Several matches:** a small list with PID, Java path, and confidence, and a Run button.
- **Minecraft still loading:** the launcher keeps the selection and retries every 1.5 seconds
  until the game is ready or the process exits.
- **Success:** the window closes after one second.
- **Failure:** the process list comes back with a Run button to retry. Diagnostics are hidden
  behind the **i** in the status row, and the latest result is also written to
  `%LOCALAPPDATA%\mcREPL\apps\last-run.log`.

Each run toggles every bundled REPL in order: an absent REPL is installed, an installed REPL is
uninstalled, and a one-shot REPL simply runs. If a module fails, the launcher reverts the modules
it changed earlier in that run, most recent first, and lists each revert in the diagnostics.
Closing the window during a run lets the run finish first. Only one launcher runs at a time; a
second launch brings the first window to the front.

## Building your own

You need Rust 1.82 or newer with the MSVC toolchain, the MSVC build tools, and a Windows SDK, on
Windows x64.

Put the inputs in `inputs/`:

- `inputs/mcrepl.jar` from the [mcREPL releases](https://github.com/obus-globus/mcrepl/releases).
  Each release also publishes the jar's SHA-256 and license texts.
- `inputs/*.mcrepl`, one or more bundles, embedded in name order. A bundle comes from
  `java -jar mcrepl.jar build Repl.java`; see the mcREPL README.

Then:

```powershell
cargo build --release
```

Both `cargo build` and `cargo test` need the inputs, because the embedded files are generated at
build time. Adding or removing files in `inputs/` triggers a rebuild. The directory and all `.jar`
and `.mcrepl` files are gitignored.

Environment variables select inputs without touching the source:

```powershell
$env:MCREPL_PRODUCT_NAME = "My mcREPL App"
$env:MCREPL_JAR = "C:\mcrepl\mcrepl.jar"
$env:MCREPL_ARTIFACTS = "C:\mcrepl\first.mcrepl;C:\mcrepl\second.mcrepl"
$env:MCREPL_ICON = "assets\alternate.ico"
cargo build --release
```

- `MCREPL_ARTIFACTS` is a `;`-separated list, and its order is the execution order. Relative
  paths resolve against the project root. Unset it with `Remove-Item Env:MCREPL_ARTIFACTS` to go
  back to discovering `inputs/`.
- `MCREPL_PRODUCT_NAME` sets the window title and the EXE's product name. The default is
  `mcREPL JEXE`.
- `MCREPL_ICON` replaces the root-level `icon.ico`.

Embedded filenames must be distinct, ignoring case, even when they come from different
directories. The build also embeds version information from `Cargo.toml` and a manifest that
declares the EXE per-monitor DPI aware, compiled with `rc.exe` from `PATH` or the newest installed
Windows 10/11 SDK; `windres.exe` is accepted too.

For an EXE you hand to others, use the release script:

```powershell
pwsh scripts/build-release.ps1
```

It runs `cargo build --release` with `--remap-path-prefix`, so the EXE records cargo's registry
and the checkout as `cargo` and `jexe` instead of your local absolute paths. Extra arguments are
passed through to `cargo build`.

## How it works

**Embedding.** The input files are compiled into the EXE and Brotli-compressed at build time when
that makes them smaller. mcREPL's `mcrepl-stored.jar`, whose entries are uncompressed, gives the
compressor the most to work with; `.mcrepl` bundles are already compressed and keep the Brotli
layer only when it still saves space. Extraction verifies each file's size and SHA-256 before use.

**Extraction.** Files are written to `%LOCALAPPDATA%\mcREPL\apps\<content-hash>`, a directory
named after the embedded files' contents, so identical files share a directory and changed files
get a new one. A file whose hash no longer matches is rewritten, and the new file replaces the old
one in a single step.

**Finding the game.** The launcher lists running processes and reads each one's executable path,
command line, parent process, and visible window title. Only `java.exe` and `javaw.exe` owned by
the current user are considered. A JVM whose command line mentions `org.gradle.launcher.daemon`,
`gradledaemon`, `idea_rt.jar`, or `org.jetbrains` is rejected. Strong signatures such as
`net.minecraft.client.main`, `net.minecraft.server`, `minecraft_server`, and `server.jar` dominate
the score; a game directory argument, Forge, Fabric, NeoForge, or ModLauncher class names, a
launcher parent process, and a Minecraft window title add smaller amounts.

**Attaching once.** A successful attachment is recorded under `.attach-state`, keyed by PID,
process creation time, and jar SHA-256. A new process that reuses an old PID therefore starts
fresh, and an attached game is attached only once. Records for exited processes are dropped at the
start of each run. A remembered attachment is checked with a read-only `info` request before
toggling, and a stale one is reattached before any module is submitted. The launcher confirms that
the selected process still has the same PID, creation time, and user before the `info` probe,
before attaching, before each toggle, and before each revert.

**Retrying.** A toggle is retried only when the mcREPL CLI reports that the game is still
starting. Child processes run with hidden windows and captured output.

## Tests

```powershell
cargo test
```

The tests cover process classification (a client and a headless server match; a Gradle daemon and
unrelated Java do not; a Minecraft window title alone is enough), PID-reuse identity keys,
duplicate-name rejection before any file is created, repair of corrupted cache content,
installation under the content-addressed directory, the exact argument vectors for `attach`,
`info`, and `toggle` with Unicode and spaces in paths, telling resident installs and uninstalls
apart from one-shot runs, reverting with an explicit `uninstall` or `run`, retrying only on the
CLI's not-ready report, and extraction of the embedded payloads to their original hashes.

## License

jexe is MIT licensed; see `LICENSE`. The embedded `mcrepl.jar` is MIT and contains ASM
(BSD-3-Clause) and jattach (Apache-2.0); their license texts are published as mcREPL release
assets. A built EXE also contains Rust crates under MIT, Apache-2.0, and BSD-3-Clause, among them
`brotli-decompressor`, `alloc-no-stdlib`, `alloc-stdlib`, and `sha2`; `Cargo.lock` lists them all.
Anyone distributing built EXEs passes these notices along.
