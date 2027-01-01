# Build guide

How to build each program from source. To set up the camera and install the result, see
the [install guide](install.md).

- [Get the code](#get-the-code)
- [Linux app and fxctl](#linux-app-and-fxctl)
- [Android app](#android-app)
- [Signing a release](#signing-a-release)
- [Troubleshooting](#troubleshooting)

## Get the code

Copy the repository's address from the **Code** button on GitHub, then:

```bash
git clone https://github.com/christo-ebi/shuttercord.git && cd shuttercord
```

Run all the commands below from the repository root unless a step says otherwise.

## Linux app and fxctl

You need [Rust](https://rustup.rs) 1.88 or newer and a C compiler. No system `-dev`
packages are required.

```bash
cargo build --release
```

| Program | Built as |
| --- | --- |
| Desktop app | `target/release/xt200-companion` |
| Command-line tool | `target/release/fxctl` |

Check that it works, with no camera needed:

```bash
./target/release/fxctl --sim ls
```

The first build takes a few minutes. Plain `cargo build` is quicker to rebuild while
developing.

## Android app

### 1. Install the tools

| Tool | Version | Notes |
| --- | --- | --- |
| Rust | 1.88 or newer | Installed with `rustup` |
| `cargo-ndk` | 4 | Builds Rust for Android |
| JDK | 21 or newer | 21 is what CI uses |
| Android SDK | Platform 37 | Through Android Studio or the command-line tools |
| Android NDK | 30.0.16248370 | This exact version |

Gradle itself comes with the project (`./gradlew`).

Add the Rust targets and `cargo-ndk`:

```bash
rustup target add aarch64-linux-android x86_64-linux-android
```

```bash
cargo install cargo-ndk --locked
```

Tell the build where your Android SDK is:

```bash
export ANDROID_HOME="$HOME/Android/Sdk"
```

Accept the SDK licences and install the NDK. Gradle can then download any other SDK parts
it needs:

```bash
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses
```

```bash
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" "ndk;30.0.16248370"
```

### 2. Build

```bash
cd android && ./gradlew :app:assembleDebug
```

This one command also compiles the Rust core and generates its Kotlin bindings.

The APKs are in `android/app/build/outputs/apk/debug/`:

| File | For |
| --- | --- |
| `app-arm64-v8a-debug.apk` | Phones |
| `app-x86_64-debug.apk` | The emulator on a PC |

### 3. Install

With USB debugging turned on and the phone connected, from the repository root:

```bash
adb install -r android/app/build/outputs/apk/debug/app-arm64-v8a-debug.apk
```

### Use Android Studio

Open the `android/` folder, not the repository root. Rust and `cargo-ndk` still have to be
installed as above.

## Signing a release

A release build is smaller and faster than a debug build:

```bash
cd android && ./gradlew :app:assembleRelease
```

**Without a key of your own, this still works:** the APK is signed with your debug key,
which is fine for your own phone but not for giving to others.

To sign with your own key:

1. Create a key, outside the repository:

   ```bash
   keytool -genkeypair -keystore ~/.android/xt200-release.jks -alias camfx -keyalg RSA -keysize 4096 -validity 10000
   ```

2. Create `~/.android/xt200-release.properties`, using your full home path:

   ```properties
   storeFile=/home/YOU/.android/xt200-release.jks
   storePassword=YOUR_PASSWORD
   keyAlias=camfx
   keyPassword=YOUR_PASSWORD
   ```

3. Build again. To keep the file somewhere else, set `XT200_SIGNING` to its path.

> **Back up both files, and never commit them.** Android only accepts an update signed with
> the same key. If you lose it, people have to uninstall the app before they can update.

### Release checklist

1. In `CHANGELOG.md`, rename **Unreleased** to the version and date, for example
   `## 1.0.0 (2027-03-01)`. Keep the wording simple: the website shows it as it is.
2. Raise `versionCode` and `versionName` in `android/app/build.gradle.kts`, build, and test.
3. Push `master`, then publish a GitHub release with the tag `v1.0.0`, the same notes, and
   the `arm64-v8a` APK.

If GitHub Pages is on, publishing the release also updates the website: the changelog
appears, and **Download** changes from "Coming soon" to the new version.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| `cargo: no such command: ndk` | Run `cargo install cargo-ndk --locked` |
| `can't find crate for core` or `std` | Add the Rust targets with `rustup target add` (step 1) |
| "SDK location not found" | Set `ANDROID_HOME`, or open `android/` once in Android Studio |
| "NDK not configured", or an NDK version error | Install NDK 30.0.16248370 exactly |
| Gradle can't find `cargo` | It looks in `~/.cargo/bin/cargo`. If yours is elsewhere, set `CARGO` to its full path |
| `INSTALL_FAILED_UPDATE_INCOMPATIBLE` | The installed app has a different signature. Uninstall it first, which erases the app's settings and import history |

To run the tests, see [Development](development.md#testing).
