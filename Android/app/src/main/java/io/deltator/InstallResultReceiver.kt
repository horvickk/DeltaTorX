package io.deltator

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.io.File

internal object ReleaseInstaller {
    private const val EXTRA_SESSION = "io.deltator.extra.INSTALL_SESSION"
    private val pending = MutableStateFlow<Intent?>(null)
    val confirmation = pending.asStateFlow()
    @Volatile private var sessionId: Int? = null

    fun canInstall(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.O || context.packageManager.canRequestPackageInstalls()

    /** Called on Dispatchers.IO. Never copy a large APK in a receiver or on the UI thread. */
    fun commit(context: Context, file: File) {
        check(canInstall(context)) { "Allow DeltaTorX to install apps first." }
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            setSize(file.length())
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
            }
        }
        val id = installer.createSession(params)
        sessionId = id
        try {
            installer.openSession(id).use { session ->
                session.openWrite("base.apk", 0, file.length()).use { out ->
                    file.inputStream().use { input -> input.copyTo(out, 64 * 1024) }
                    session.fsync(out)
                }
                // PackageInstaller supplies EXTRA_STATUS and, when needed, the confirmation intent.
                val result = PendingIntent.getBroadcast(
                    context, id, Intent(context, InstallResultReceiver::class.java).putExtra(EXTRA_SESSION, id),
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
                )
                session.commit(result.intentSender)
            }
        } catch (e: Exception) {
            sessionId = null
            runCatching { installer.abandonSession(id) }
            throw e
        }
    }

    fun onResult(context: Context, intent: Intent) {
        val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, intent.getIntExtra(EXTRA_SESSION, -1))
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        // The system can deliver the final callback to a newly installed process.
        if (status == PackageInstaller.STATUS_SUCCESS) {
            sessionId = null
            pending.value = null
            ReleaseChecker.installed(context)
            return
        }
        if (id != sessionId) return
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            @Suppress("DEPRECATION")
            val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)
            if (confirm != null) {
                // A background receiver cannot reliably open UI. Only a resumed activity consumes this.
                pending.value = confirm
                return
            }
        }
        val reason = when (status) {
            PackageInstaller.STATUS_FAILURE_ABORTED -> "Installation cancelled. Tap Install to try again."
            PackageInstaller.STATUS_FAILURE_STORAGE -> "Not enough space to install. Free some space and retry."
            PackageInstaller.STATUS_FAILURE_BLOCKED -> "Android blocked installation. Check your installation settings."
            PackageInstaller.STATUS_FAILURE_INVALID -> "Invalid APK. Tap Retry to download it again."
            PackageInstaller.STATUS_PENDING_USER_ACTION -> "Android did not return an installer. Try again."
            else -> intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "Installation failed. Try again."
        }
        sessionId = null
        pending.value = null
        ReleaseChecker.failure(context, reason, downloadAgain = status == PackageInstaller.STATUS_FAILURE_INVALID)
    }

    fun confirm(context: Context, intent: Intent) {
        if (!pending.compareAndSet(intent, null)) return
        try {
            context.startActivity(intent)
        } catch (e: Exception) {
            abandon(context, "Could not open the installer: ${e.message}")
        }
    }

    fun abandon(context: Context, reason: String) {
        val id = sessionId ?: return
        sessionId = null
        pending.value = null
        runCatching { context.packageManager.packageInstaller.abandonSession(id) }
        ReleaseChecker.failure(context, reason)
    }
}

class InstallResultReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        ReleaseInstaller.onResult(context, intent)
    }
}
