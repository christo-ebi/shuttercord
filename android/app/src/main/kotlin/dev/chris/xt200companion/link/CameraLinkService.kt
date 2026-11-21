package dev.chris.xt200companion.link

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import dev.chris.xt200companion.MainActivity
import dev.chris.xt200companion.R
import dev.chris.xt200companion.XtApplication
import dev.chris.xt200companion.data.LinkStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Keeps the process alive while the app holds a link to the camera (connected,
 * importing, remote shooting), so turning the screen off or switching apps doesn't
 * drop a transfer. It owns nothing: the [dev.chris.xt200companion.data.CameraRepository]
 * does the work; this shows the ongoing notification and stops itself when the
 * link ends.
 */
class CameraLinkService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var watching = false

    private val cameras get() = (application as XtApplication).cameras

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_DISCONNECT -> cameras.disconnect()
            ACTION_STOP_IMPORT -> cameras.stopImport()
        }
        val status = cameras.link.value
        // Must be called promptly after startForegroundService, even if we stop right away.
        startForeground(
            NOTIFICATION_ID,
            notification(status ?: LinkStatus("Disconnecting", "")),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
        )
        if (!watching) {
            watching = true
            scope.launch {
                cameras.link.collect { s ->
                    if (s == null) {
                        stopForeground(STOP_FOREGROUND_REMOVE)
                        stopSelf()
                    } else {
                        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(s))
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun notification(s: LinkStatus): Notification {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val action = if (s.importing) {
            NotificationCompat.Action(0, "Stop import", self(ACTION_STOP_IMPORT, 1))
        } else {
            NotificationCompat.Action(0, "Disconnect", self(ACTION_DISCONNECT, 2))
        }
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(s.title)
            .setContentText(s.text)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(if (s.importing) NotificationCompat.CATEGORY_PROGRESS else NotificationCompat.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .apply { s.progress?.let { setProgress(1000, (it * 1000).toInt(), false) } }
            .addAction(action)
            .build()
    }

    private fun self(action: String, code: Int): PendingIntent = PendingIntent.getService(
        this,
        code,
        Intent(this, CameraLinkService::class.java).setAction(action),
        PendingIntent.FLAG_IMMUTABLE,
    )

    companion object {
        private const val TAG = "CameraLinkService"
        private const val CHANNEL = "link"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_DISCONNECT = "disconnect"
        private const val ACTION_STOP_IMPORT = "stop-import"

        /**
         * Start the service whenever the app holds a link. Call once, from the
         * Application. Links only start from the app's own UI, so the app is in the
         * foreground when the service starts.
         */
        fun follow(context: Context, scope: CoroutineScope, link: kotlinx.coroutines.flow.StateFlow<LinkStatus?>) {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "Camera connection", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "Shown while the app is connected to the camera or importing photos."
                    setShowBadge(false)
                },
            )
            scope.launch {
                link.map { it != null }.distinctUntilChanged().collect { active ->
                    if (!active) return@collect
                    try {
                        context.startForegroundService(Intent(context, CameraLinkService::class.java))
                    } catch (e: IllegalStateException) {
                        // Started while in the background (shouldn't happen): the link still
                        // works while the app is visible.
                        Log.w(TAG, "could not start the link service", e)
                    }
                }
            }
        }
    }
}
