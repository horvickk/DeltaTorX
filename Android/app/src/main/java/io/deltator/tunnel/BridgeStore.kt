package io.deltator.tunnel

import android.content.Context
import io.deltator.AppState
import io.deltator.util.AppLog as Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean

/** Cache bridge lists locally. Failed downloads leave the last usable files in place. */
object BridgeStore {
    private const val TAG = "BridgeStore"
    private const val UPDATE_INTERVAL_MS = 24L * 60 * 60 * 1000
    private const val CONNECT_TIMEOUT_MS = 20_000
    private const val READ_TIMEOUT_MS = 20_000

    /**
     * Bumped when the shape or the names of the sources changed, so an upgrade
     * refreshes the cache once instead of keeping a list written by older code.
     */
    private const val KEY_LAST_UPDATE = "bridges_last_update_v5"
    private const val KEY_LAST_ATTEMPT = "bridges_last_attempt_v5"
    private const val RETRY_INTERVAL_MS = 60L * 60 * 1000

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val updateInProgress = AtomicBoolean(false)

    private fun prefs(context: Context): android.content.SharedPreferences =
        context.getSharedPreferences("deltator", Context.MODE_PRIVATE)

    private fun sources(): Map<String, List<String>> = ParallelTorManager.BRIDGE_SOURCES

    fun dir(context: Context): File = File(context.filesDir, "bridges")

    fun file(context: Context, name: String): File = File(dir(context), "$name.txt")

    /** Cached bridge lines, or null when not cached yet (or cached empty). */
    fun lines(context: Context, name: String): String? {
        val f = file(context, name)
        if (!f.exists()) return null
        val text = f.readText().trim()
        return text.ifEmpty { null }
    }

    /** Persist bridge lines (blank content is ignored). */
    fun saveLines(context: Context, name: String, content: String) {
        if (content.isBlank()) return
        val target = file(context, name)
        target.parentFile?.mkdirs()
        val tmp = File(target.parentFile, "$name.txt.tmp")
        tmp.writeText(content)
        if (!tmp.renameTo(target)) {
            target.writeText(content)
            tmp.delete()
        }
    }

    private fun countLines(content: String): Int =
        content.lineSequence().count { it.isNotBlank() && !it.trimStart().startsWith("#") }

    fun stats(context: Context): Map<String, Int> =
        sources().keys.associateWith { name ->
            lines(context, name)?.let { countLines(it) } ?: 0
        }

    fun lastUpdatedMillis(context: Context): Long =
        prefs(context).getLong(KEY_LAST_UPDATE, 0L)

    /** Bound retries across process restarts. A manual refresh can always override this. */
    fun shouldAutoUpdate(context: Context): Boolean {
        val now = System.currentTimeMillis()
        val attempt = prefs(context).getLong(KEY_LAST_ATTEMPT, 0L)
        return now - attempt !in 0L until RETRY_INTERVAL_MS &&
            now - lastUpdatedMillis(context) !in 0L until UPDATE_INTERVAL_MS
    }

    private fun updateInternal(context: Context) {
        prefs(context).edit().putLong(KEY_LAST_ATTEMPT, System.currentTimeMillis()).apply()
        var ok = 0
        sources().forEach { (name, urls) ->
            if (urls.isEmpty()) {
                if (!file(context, name).exists()) {
                    ParallelTorManager.readBundled(context, name, urls)?.let { saveLines(context, name, it) }
                }
                return@forEach
            }
            val bodies = urls.mapNotNull { url ->
                val body = downloadText(url)
                if (body.isNotBlank() && !body.trimStart().startsWith("<")) {
                    body
                } else {
                    Log.w(TAG, "Empty download for $url")
                    null
                }
            }
            if (bodies.isEmpty()) return@forEach
            val merged = ParallelTorManager.mergeBridgeLists(bodies)
            if (merged.isNotBlank()) {
                if (lines(context, name) != merged) saveLines(context, name, merged)
                ok++
            }
        }
        if (ok == 0) throw java.io.IOException("No bridge lists could be updated")
        prefs(context).edit().putLong(KEY_LAST_UPDATE, System.currentTimeMillis()).apply()
    }

    /** Push the cached stats into [AppState] for the UI. */
    fun refreshState(context: Context) {
        // Counted once: stats() re-reads and re-counts every cached file on each
        // call, and the copy below asks for one count per transport.
        val counts = stats(context)
        AppState.updateBridge {
            it.copy(
                updating = updateInProgress.get(),
                lastUpdateMillis = lastUpdatedMillis(context),
                vanilla = counts[ParallelTorManager.TRANSPORT_VANILLA] ?: 0,
                obfs4 = counts[ParallelTorManager.TRANSPORT_OBFS4] ?: 0,
                webtunnel = counts[ParallelTorManager.TRANSPORT_WEBTUNNEL] ?: 0,
                snowflake = counts[ParallelTorManager.TRANSPORT_SNOWFLAKE] ?: 0,
                dnstt = counts[ParallelTorManager.TRANSPORT_DNSTT] ?: 0,
                meekLite = counts[ParallelTorManager.TRANSPORT_MEEK_LITE] ?: 0,
                fresh = counts[ParallelTorManager.TRANSPORT_FRESH] ?: 0,
                combined = ParallelTorManager.COMBINED_SOURCES.sumOf { name -> counts[name] ?: 0 },
                memory = BridgeMemory.countsByTransport(context),
                error = null
            )
        }
    }

    /**
     * Push only the memory counts, for when a connect has just proven bridges.
     *
     * [refreshState] re-counts every cached list, which is wasted work here: the
     * lists did not change, only the pools did. And the pool numbers are the ones
     * written during a connect, so reading them from the next app start onwards
     * means the mem figure on screen sits at its old value for the whole session
     * in which it actually grew.
     */
    fun refreshMemory(context: Context) {
        AppState.updateBridge { it.copy(memory = BridgeMemory.countsByTransport(context)) }
    }

    /** Kick off a background bridge update; the UI observes progress via [AppState]. */
    fun update(context: Context) {
        if (!updateInProgress.compareAndSet(false, true)) return
        AppState.updateBridge { it.copy(updating = true, error = null) }
        scope.launch {
            val failure = try {
                updateInternal(context)
                null
            } catch (e: Exception) {
                Log.e(TAG, "Bridge update failed", e)
                e.message ?: "Update failed"
            }
            updateInProgress.set(false)
            refreshState(context)
            if (failure != null) {
                AppState.updateBridge { it.copy(error = failure) }
            }
        }
    }

    /** Auto-update once a day (or when no cache exists); best-effort, never throws. */
    fun autoUpdateIfStale(context: Context) {
        try {
            if (shouldAutoUpdate(context)) {
                Log.i(TAG, "Bridges are stale; auto-updating")
                update(context)
            }
        } catch (e: Exception) {
            Log.e(TAG, "Auto-update check failed", e)
        }
    }

    private fun downloadText(url: String): String {
        Log.i(TAG, "Downloading $url")
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = CONNECT_TIMEOUT_MS
        conn.readTimeout = READ_TIMEOUT_MS
        conn.setRequestProperty("User-Agent", "DeltaTor/1.0")
        return try {
            if (conn.responseCode == HttpURLConnection.HTTP_OK) {
                BufferedReader(InputStreamReader(conn.inputStream)).use { it.readText() }
            } else {
                Log.e(TAG, "HTTP ${conn.responseCode} for $url")
                ""
            }
        } finally {
            conn.disconnect()
        }
    }
}