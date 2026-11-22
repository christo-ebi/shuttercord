package dev.chris.xt200companion

import android.app.Application
import dev.chris.xt200companion.data.AppSettings
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.data.PairingState
import dev.chris.xt200companion.link.CameraLinkService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/** Owns the camera link for the whole process, so screens come and go without dropping it. */
class XtApplication : Application() {
    val settings: AppSettings by lazy { AppSettings(this) }
    val cameras: CameraRepository by lazy { CameraRepository(this, settings) }

    override fun onCreate() {
        super.onCreate()
        Diagnostics.start(this)
        val scope = MainScope()
        CameraLinkService.follow(this, scope, cameras.link)
        logChanges(scope)
    }

    /** The app's side of the story in the diagnostics log: what the user saw happen. */
    private fun logChanges(scope: CoroutineScope) {
        scope.launch {
            cameras.state.map(::describe).distinctUntilChanged().collect { Diagnostics.info("connection", it) }
        }
        scope.launch {
            cameras.pairing.map {
                when (it) {
                    PairingState.Ready -> "ready"
                    is PairingState.Searching -> "searching: ${it.step}"
                    is PairingState.Paired -> "paired with ${it.camera.model} (firmware ${it.camera.firmware})"
                    is PairingState.Failed -> "failed: ${it.message}"
                }
            }.distinctUntilChanged().collect { Diagnostics.info("pairing", it) }
        }
        scope.launch {
            cameras.import.map {
                when (it) {
                    ImportState.Idle -> null
                    is ImportState.Running -> if (it.stopping) "stopping" else "running (${it.count} files)"
                    is ImportState.Done -> "done: ${it.copied} copied, ${it.skipped} skipped, ${it.failures.size} failed" +
                        (if (it.stopped) " (stopped)" else "") +
                        it.failures.take(5).joinToString("") { f -> "; ${f.name}: ${f.reason}" }
                    is ImportState.Failed -> "failed after ${it.copied}: ${it.message}"
                }
            }.distinctUntilChanged().collect { if (it != null) Diagnostics.info("import", it) }
        }
        scope.launch {
            cameras.locationShare.map { it.toString() }.distinctUntilChanged().collect { Diagnostics.info("location", it) }
        }
        scope.launch {
            cameras.usb.camera.map { it.toString().substringBefore("(device=") }.distinctUntilChanged()
                .collect { Diagnostics.info("usb", it) }
        }
        scope.launch { cameras.messages.collect { Diagnostics.info("message", it) } }
    }

    private fun describe(s: ConnectionState): String = when (s) {
        ConnectionState.Idle -> "idle"
        is ConnectionState.Connecting -> "connecting: ${s.step}" + if (s.awaitingOk) " (waiting for OK on the camera)" else ""
        is ConnectionState.Connected ->
            "connected ${if (s.usb) "by USB" else "over Wi-Fi"}: ${s.info.model} firmware ${s.info.firmware}, ${s.photoCount} files, ${s.info.link}"
        is ConnectionState.Failed -> "failed: ${s.message}"
    }
}
