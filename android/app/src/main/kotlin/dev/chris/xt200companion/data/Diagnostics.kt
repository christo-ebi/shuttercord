package dev.chris.xt200companion.data

import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.content.FileProvider
import dev.chris.xt200companion.BuildConfig
import dev.chris.xt200companion.core.appLog
import dev.chris.xt200companion.core.startLogging
import java.io.File
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/**
 * The diagnostics log the user can send when something goes wrong with the real
 * camera: the core's own log (connection steps, timings, errors), the app's state
 * changes, and crashes, in one rotating file under `files/logs`.
 */
object Diagnostics {
    @Volatile private var started = false

    /** Start logging and record crashes. Call once from the Application. */
    fun start(context: Context) {
        if (started) return
        started = true
        startLogging(File(context.filesDir, "logs").path)
        log("info", "app", "start · ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}) · Android ${Build.VERSION.RELEASE} (${Build.VERSION.SDK_INT})")
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, e ->
            runCatching { log("error", "crash", "${thread.name}: ${e.stackTraceToString()}") }
            previous?.uncaughtException(thread, e)
        }
    }

    fun log(level: String, tag: String, message: String) {
        if (started) runCatching { appLog(level, tag, message) }
    }

    fun info(tag: String, message: String) = log("info", tag, message)
    fun warn(tag: String, message: String) = log("warn", tag, message)

    /**
     * One text file with a short header and the log (oldest first), ready to share.
     * [summary]: extra lines for the header (connection, settings).
     */
    fun report(context: Context, summary: List<String>): File {
        val logs = File(context.filesDir, "logs")
        val dir = File(context.cacheDir, "diagnostics").apply {
            mkdirs()
            listFiles()?.forEach { it.delete() }
        }
        val stamp = LocalDateTime.now().format(DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss"))
        val out = File(dir, "xt200-companion-diagnostics-$stamp.txt")
        out.bufferedWriter().use { w ->
            w.appendLine("X-T200 Companion diagnostics")
            w.appendLine("App ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            w.appendLine("Phone ${Build.MANUFACTURER} ${Build.MODEL} · Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
            w.appendLine("Created ${LocalDateTime.now()}")
            summary.forEach { w.appendLine(it) }
            w.appendLine("—".repeat(40))
            for (name in listOf("core.log.1", "core.log")) {
                val f = File(logs, name)
                if (f.exists()) f.bufferedReader().use { it.copyTo(w) }
            }
        }
        return out
    }

    /** Open the share sheet for [file]. */
    fun share(context: Context, file: File) {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_STREAM, uri)
            .putExtra(Intent.EXTRA_SUBJECT, file.name)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        context.startActivity(Intent.createChooser(send, "Share diagnostics").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    /** Delete the log (e.g. before reproducing a problem). */
    fun clear(context: Context) {
        File(context.filesDir, "logs").listFiles()?.forEach { if (it.name.endsWith(".1")) it.delete() }
        File(context.filesDir, "logs/core.log").takeIf { it.exists() }?.writeText("")
        info("app", "log cleared")
    }
}
