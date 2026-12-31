package io.deltator

import android.content.Context
import android.os.Build
import android.os.SystemClock
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import io.deltator.util.AppLog as Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit

/** One writer for foreground checks, background checks and retries. No activity is retained. */
internal object ReleaseChecker {
    private const val TAG = "ReleaseChecker"
    private const val API_LATEST = "https://api.github.com/repos/$REPO/releases/latest"
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val transfer = Mutex()
    private val updates = MutableStateFlow(UpdateState(checking = true))
    val state = updates.asStateFlow()
    private var restored = false
    private var checkedAt: Long? = null

    private fun store(context: Context) = ReleaseStore(
        File(context.filesDir, "updates"), BuildConfig.VERSION_NAME, Build.SUPPORTED_ABIS.toList()
    )

    fun refresh(context: Context, force: Boolean = false) {
        val app = context.applicationContext
        scope.launch { check(app, force) }
    }

    suspend fun check(context: Context, force: Boolean): Boolean = withContext(Dispatchers.IO) {
        if (!transfer.tryLock()) return@withContext true
        try {
            val store = store(context)
            if (!restored) {
                val cached = runCatching { store.restore() }.onFailure {
                    Log.w(TAG, "Cannot read pending release: ${it.message}")
                }.getOrNull()
                store.prune(cached)
                if (cached != null) {
                    // This is independent of GitHub. A cold notification tap must work offline.
                    if (runCatching { cached.isComplete(store.apk(cached)) }.getOrDefault(false)) {
                        updates.value = UpdateState(cached, UpdatePhase.READY)
                    } else {
                        updates.value = UpdateState(cached, UpdatePhase.FAILED, error = "Download interrupted.")
                    }
                } else {
                    UpdateNotifications.clear(context)
                }
                restored = true
            }
            val current = state.value
            if (current.phase == UpdatePhase.INSTALLING) return@withContext true
            if (current.needsAttention) UpdateNotifications.show(context, current, reminder = true)
            if (!force && checkedAt?.let { SystemClock.elapsedRealtime() - it < 300_000 } == true) {
                return@withContext true
            }

            updates.update { it.copy(checking = true, checkError = "") }
            val latest = latestRelease()
            checkedAt = SystemClock.elapsedRealtime()
            val active = state.value
            val pending = active.release
            // A delayed API response cannot undo an install request or replace a newer download.
            if (active.phase == UpdatePhase.INSTALLING || latest == null) return@withContext true
            if (pending != null) {
                val order = ReleaseCatalog.compareVersions(latest.version, pending.version)
                if (order < 0 || (order == 0 && active.phase == UpdatePhase.READY &&
                        latest.name == pending.name && latest.sha256 == pending.sha256)) return@withContext true
            }
            val next = UpdateState(latest, UpdatePhase.DOWNLOADING, total = latest.size)
            if (!updates.compareAndSet(active, next)) return@withContext true
            download(context, store, latest)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w(TAG, "Update check failed: ${e.message}")
            updates.update { it.copy(checkError = "Check failed: ${e.message ?: "connection unavailable"}") }
            false
        } finally {
            updates.update { it.copy(checking = false) }
            transfer.unlock()
        }
    }

    fun retry(context: Context) {
        val app = context.applicationContext
        val release = state.value.release ?: return
        scope.launch {
            transfer.withLock {
                val active = state.value
                if (active.phase != UpdatePhase.FAILED || active.release != release) return@launch
                updates.value = UpdateState(release, UpdatePhase.DOWNLOADING, total = release.size)
                download(app, store(app), release)
            }
        }
    }

    private fun latestRelease(): ReleaseAsset? {
        val installed = BuildConfig.VERSION_NAME
        val abis = Build.SUPPORTED_ABIS.toList()
        return try {
            get(API_LATEST, 8_000) { connection ->
                val body = connection.inputStream.bufferedReader().use { it.readText() }
                ReleaseCatalog.newer(JSONObject(body), installed, abis)
            }
        } catch (e: Exception) {
            if (e is CancellationException) throw e
            Log.w(TAG, "Release API unavailable, checking published APK checksums: ${e.message}")
            get("$RELEASES/latest/download/SHA256SUMS.txt", 10_000) { connection ->
                val checksums = connection.inputStream.bufferedReader().use { it.readText() }
                ReleaseCatalog.fromChecksums(checksums, installed, abis)
            }
        }
    }

    private suspend fun download(context: Context, store: ReleaseStore, asset: ReleaseAsset): Boolean {
        val file = store.apk(asset)
        val part = File(store.directory, "${asset.name}.part")
        try {
            store.save(asset)
            store.prune(asset)
            UpdateNotifications.show(context, state.value)
            get(asset.url, 30_000) { conn ->
                val total = asset.size.takeIf { it > 0 } ?: conn.contentLengthLong
                val buffer = ByteArray(64 * 1024)
                var done = 0L
                var lastPost = 0L
                conn.inputStream.use { input ->
                    part.outputStream().use { out ->
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val n = input.read(buffer)
                            if (n < 0) break
                            done += n
                            if (total > 0 && done > total) throw IOException("APK larger than expected")
                            out.write(buffer, 0, n)
                            val now = SystemClock.elapsedRealtime()
                            if (now - lastPost >= 500) {
                                lastPost = now
                                updates.update { it.copy(bytes = done, total = total) }
                                UpdateNotifications.show(context, state.value)
                            }
                        }
                    }
                }
                if (total > 0 && done != total) throw IOException("Incomplete APK")
            }
            if (!asset.isComplete(part)) throw IOException("APK verification failed")
            if (!part.renameTo(file)) throw IOException("Could not save the APK")
            updates.value = UpdateState(asset, UpdatePhase.READY)
            UpdateNotifications.show(context, state.value)
            return true
        } catch (e: Exception) {
            part.delete()
            Log.w(TAG, "Download failed: ${e.message}")
            updates.value = UpdateState(asset, UpdatePhase.FAILED, error = "Download failed. Tap Retry to try again.")
            UpdateNotifications.show(context, state.value)
            if (e is CancellationException) throw e
            return false
        }
    }

    private inline fun <T> get(url: String, timeout: Int, read: (HttpURLConnection) -> T): T {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.connectTimeout = minOf(timeout, 15_000)
            connection.readTimeout = timeout
            connection.useCaches = false
            connection.setRequestProperty("User-Agent", "DeltaTorX-Android")
            if (connection.responseCode != 200) throw IOException("HTTP ${connection.responseCode}")
            return read(connection)
        } finally {
            connection.disconnect()
        }
    }

    fun install(context: Context, asset: ReleaseAsset) {
        val app = context.applicationContext
        val previous = updates.getAndUpdate {
            if (it.release == asset && it.phase == UpdatePhase.READY) it.copy(phase = UpdatePhase.INSTALLING, error = "")
            else it
        }
        if (previous.release != asset || previous.phase != UpdatePhase.READY) return
        scope.launch {
            try {
                val file = store(app).apk(asset)
                if (!asset.isComplete(file)) {
                    failure(app, "The APK is missing or damaged. Download it again.", downloadAgain = true)
                    return@launch
                }
                ReleaseInstaller.commit(app, file)
            } catch (e: Exception) {
                Log.w(TAG, "Install failed: ${e.message}")
                failure(app, "Cannot start installation: ${e.message}")
            }
        }
    }

    fun failure(context: Context, reason: String, downloadAgain: Boolean = false) {
        updates.update { current ->
            if (current.release == null || current.phase == UpdatePhase.DOWNLOADING) current else current.copy(
                phase = if (downloadAgain) UpdatePhase.FAILED else UpdatePhase.READY, error = reason
            )
        }
        UpdateNotifications.show(context, state.value)
    }

    fun installed(context: Context) {
        updates.value = UpdateState()
        UpdateNotifications.clear(context)
    }
}

class ReleaseWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result =
        if (ReleaseChecker.check(applicationContext, force = true) || runAttemptCount >= 2) Result.success()
        else Result.retry()

    companion object {
        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<ReleaseWorker>(6, TimeUnit.HOURS)
                .setInitialDelay(6, TimeUnit.HOURS)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(
                "app_release_check", ExistingPeriodicWorkPolicy.KEEP, request
            )
        }
    }
}
