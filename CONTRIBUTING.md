# Contributing to ShutterCord

Thanks for your interest! Bug reports, testing on a real camera, documentation and code are
all welcome.

## Report a problem

Open a GitHub issue with:

- What you did, what you expected and what happened
- Your phone model and Android version, or your Linux distribution
- Your camera's firmware version
- A log, if you can: **Settings → Share diagnostics** in the Android app, or run the
  desktop program with `RUST_LOG=debug`

**Read a log before posting it.** The Android log contains file names, your phone model,
and the camera's Bluetooth address and Wi-Fi name. Remove anything you'd rather keep
private.

## Test with a real camera

This is one of the most useful ways to help. Several features have only been tested with
the simulated camera: see [what needs checking](docs/roadmap.md#needs-checking-on-a-real-camera).

## Ground rules

These two rules protect the project and people's cameras. Changes that break them can't be
merged.

### 1. Clean room

- **Never** use decompiled or disassembled FUJIFILM apps, firmware or SDK files, and don't
  post them in issues.
- Do use your own captures of the camera's traffic, public standards, and open-source
  projects whose licence allows it. Credit them in [THIRD_PARTY.md](THIRD_PARTY.md).
- Every protocol fact goes into [`spec/`](spec/) with its source.
  [How to add one](docs/development.md#add-a-protocol-fact).

### 2. Safety

- Every command to the camera goes through the
  [safety policy](docs/architecture.md#safety-policy). Never bypass it.
- To allow something new, show a capture that explains what it does, and add a test.
- Test anything that writes with an SD card you can afford to lose.

## Keep private data out

Captures and bug reports can contain pairing tokens, device addresses, serial numbers and
your location. The `captures/` folder and `bugreport*.zip` are ignored by git. Keep it that
way, and leave real values out of `spec/`, tests and issues.

## Send a change

1. For anything large, open an issue first so we can agree on the approach.
2. Set up your tools with the [build guide](docs/build.md), and skim the
   [architecture](docs/architecture.md).
3. Make your change on a branch, with tests. The simulated camera covers most cases.
4. Run the checks:

   ```bash
   cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   ```

   For Android changes, also run this in `android/`:

   ```bash
   ./gradlew :app:testDebugUnitTest :app:lintDebug
   ```

5. Update the docs if behaviour changed.
6. Open a pull request that says what changed, why, and how you tested it, including
   whether you used a real camera.

By contributing, you agree that your work is released under the [MIT licence](LICENSE).
