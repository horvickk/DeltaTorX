package io.deltator

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import io.deltator.util.AppLog as Log

internal object UpdateNotifications {
    const val ACTION_OPEN = "io.deltator.action.UPDATE"
    const val EXTRA_INSTALL = "io.deltator.extra.INSTALL_TOKEN"
    private const val ID = 42

    fun clear(context: Context) {
        context.getSystemService(NotificationManager::class.java).cancel(ID)
    }

    /** The notification remains actionable after a process restart and while permission is missing. */
    fun show(context: Context, state: UpdateState, reminder: Boolean = false) {
        val asset = state.release ?: return
        val progress = state.phase == UpdatePhase.DOWNLOADING
        val ready = state.phase == UpdatePhase.READY
        val intent = Intent(context, MainActivity::class.java)
            .setAction(ACTION_OPEN)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        if (ready) intent.putExtra(EXTRA_INSTALL, asset.installToken)
        val tap = PendingIntent.getActivity(
            context, ID, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val title = when (state.phase) {
            UpdatePhase.DOWNLOADING -> "Downloading DeltaTorX ${asset.version}"
            UpdatePhase.FAILED -> "DeltaTorX ${asset.version} download failed"
            else -> "DeltaTorX ${asset.version} ready"
        }
        val text = when {
            progress -> state.progress?.let { "${(it * 100).toInt()}% downloaded" } ?: "Downloading update…"
            state.error.isNotBlank() -> state.error
            else -> "Tap to install the update."
        }
        val notification = NotificationCompat.Builder(context, TorVpnService.CHANNEL_UPDATES)
            .setSmallIcon(R.drawable.ic_tor)
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(tap)
            .setAutoCancel(false)
            .setOngoing(progress || ready)
            .setOnlyAlertOnce(progress || reminder)
            .setSilent(progress || reminder)
            .setPriority(if (progress) NotificationCompat.PRIORITY_LOW else NotificationCompat.PRIORITY_HIGH)
        if (progress) {
            notification.setProgress(100, ((state.progress ?: 0f) * 100).toInt(), state.progress == null)
        } else {
            notification.addAction(0, if (ready) "Install" else "Open update", tap)
        }
        try {
            context.getSystemService(NotificationManager::class.java).notify(ID, notification.build())
        } catch (e: Exception) {
            // The in-app card and dialog work without the notification permission.
            Log.w("Updates", "Cannot post update notification: ${e.message}")
        }
    }
}
