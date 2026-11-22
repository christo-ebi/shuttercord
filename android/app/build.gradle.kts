import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

/** Phones (arm64) and the emulator on this machine (x86_64). */
val rustAbis = listOf("arm64-v8a", "x86_64")

android {
    namespace = "dev.chris.xt200companion"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.chris.xt200companion"
        minSdk = 36
        targetSdk = 37
        versionCode = 6
        versionName = "0.5.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += rustAbis }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Until a release key exists, release builds are signed with the debug key.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging { jniLibs { useLegacyPackaging = false } }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
        optIn.addAll(
            "androidx.compose.material3.ExperimentalMaterial3Api",
            "androidx.compose.material3.ExperimentalMaterial3ExpressiveApi",
        )
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.viewmodel.navigation3)
    implementation(libs.androidx.navigation3.runtime)
    implementation(libs.androidx.navigation3.ui)
    implementation(libs.androidx.splashscreen)
    implementation(libs.androidx.profileinstaller)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons.extended)
    implementation(libs.kotlinx.serialization.core)
    // Colour schemes from a seed colour (a photo's), and picking that colour from pixels.
    implementation(libs.material.color.utilities)
    implementation(libs.kotlinx.coroutines.android)
    // UniFFI's Kotlin bindings call into libfx_ffi.so through JNA.
    implementation("${libs.jna.get()}@aar")

    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)
    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.rules)
    androidTestImplementation(libs.androidx.test.ext.junit)
}

// ---- The Rust core (crates/fx-ffi): built with cargo-ndk, bindings from UniFFI ----

val repoRoot: Directory = rootProject.layout.projectDirectory.dir("..")
val cargoPath: String = providers.environmentVariable("CARGO")
    .orElse(System.getProperty("user.home") + "/.cargo/bin/cargo").get()

/** Runs cargo with the user's toolchain on PATH (cargo-ndk calls cargo again). */
abstract class CargoTask : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Input abstract val cargo: Property<String>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val rustSources: ConfigurableFileCollection

    protected fun cargo(vararg args: String, env: Map<String, String> = emptyMap()) {
        val bin = File(cargo.get()).parent
        exec.exec {
            workingDir = workspace.get().asFile
            environment("PATH", "$bin:${System.getenv("PATH")}")
            env.forEach { (k, v) -> environment(k, v) }
            commandLine(listOf(cargo.get()) + args)
        }
    }
}

/** libfx_ffi.so for each ABI, laid out as jniLibs/<abi>/. */
abstract class CargoNdkTask : CargoTask() {
    @get:Input abstract val abis: ListProperty<String>
    @get:Internal abstract val ndkDir: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val targets = abis.get().flatMap { listOf("-t", it) }.toTypedArray()
        cargo(
            "ndk", *targets, "-P", "36", "-o", outputDir.get().asFile.absolutePath,
            "build", "-p", "fx-ffi", "--release",
            env = mapOf("ANDROID_NDK_HOME" to ndkDir.get().asFile.absolutePath),
        )
    }
}

/** Kotlin bindings generated from the built library's UniFFI metadata. */
abstract class UniffiBindgenTask : CargoTask() {
    @get:InputDirectory abstract val jniLibs: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        cargo(
            "run", "-q", "-p", "fx-ffi", "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
            "generate", "--library", jniLibs.get().file("arm64-v8a/libfx_ffi.so").asFile.absolutePath,
            "--language", "kotlin", "--no-format", "--out-dir", out.absolutePath,
        )
    }
}

val rustInputs = fileTree(repoRoot) {
    include("crates/**/*.rs", "crates/**/Cargo.toml", "Cargo.toml", "Cargo.lock", "spec/*.yaml")
    exclude("crates/fx-desktop/**", "crates/fxctl/**")
}

val cargoNdk = tasks.register<CargoNdkTask>("cargoNdk") {
    cargo = cargoPath
    workspace = repoRoot
    rustSources.from(rustInputs)
    abis = rustAbis
    ndkDir = androidComponents.sdkComponents.ndkDirectory
    outputDir = layout.buildDirectory.dir("rust/jniLibs")
}

val uniffiBindgen = tasks.register<UniffiBindgenTask>("uniffiBindgen") {
    cargo = cargoPath
    workspace = repoRoot
    rustSources.from(rustInputs)
    jniLibs = cargoNdk.flatMap { it.outputDir }
    outputDir = layout.buildDirectory.dir("generated/uniffi/kotlin")
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoNdk, CargoNdkTask::outputDir)
        variant.sources.kotlin?.addGeneratedSourceDirectory(uniffiBindgen, UniffiBindgenTask::outputDir)
    }
}
