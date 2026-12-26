package io.deltator

import android.content.Context
import android.os.SystemClock
import android.util.AtomicFile
import io.deltator.tunnel.TorSocksBridge
import io.deltator.util.AppLog as Log
import kittoku.osc.SharedBridge
import kittoku.osc.SstpMode
import kittoku.osc.SstpParams
import kittoku.osc.control.Controller
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.selects.select
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.URL
import java.util.concurrent.atomic.AtomicReference

private const val TAG = "ChainList"
private const val SSTP_URL =
    "https://raw.githubusercontent.com/the-Delta-Kronecker/Vpn-Gate/main/sstp_hosts.txt"
private const val CSV_URL = "https://www.vpngate.net/api/iphone/"
private const val NO_DELAY = -1L
private const val FAILED = -2L

/** Only the directory is persistent. Delays belong to the current Tor session. */
object ProxyChainManager {

    /** A section header found in the host list: one country, any count. */
    data class Country(val code: String, val name: String)

    data class Server(
        val host: String,
        val port: Int,
        val delayMs: Long = NO_DELAY,
        /** Where the host sits, straight from the file's section headers. */
        val countryCode: String = "",
        val countryName: String = ""
    ) {
        val key: String get() = "$host:$port"
        val tested: Boolean get() = delayMs >= 0
        val failed: Boolean get() = delayMs == FAILED
    }

    /** Keep source order stable. The sheet ranks servers inside each country. */
    data class ListState(
        val servers: List<Server> = emptyList(),
        val updatedAtMillis: Long = 0L,
        val countries: List<Country> = emptyList()
    )

    private val listLock = Any()
    private val testJob = AtomicReference<Job?>(null)
    private val _listState = MutableStateFlow(ListState())
    val listState: StateFlow<ListState> = _listState.asStateFlow()
    private val _fetching = MutableStateFlow(false)
    val fetching: StateFlow<Boolean> = _fetching.asStateFlow()
    private val _fetchFailed = MutableStateFlow(false)
    val fetchFailed: StateFlow<Boolean> = _fetchFailed.asStateFlow()

    private fun file(context: Context) = AtomicFile(File(context.filesDir, "proxy_chain.json"))

    fun clearProbes() {
        synchronized(listLock) {
            testJob.get()?.cancel()
            val old = _listState.value
            if (old.servers.any { it.delayMs != NO_DELAY }) {
                _listState.value = old.copy(servers = old.servers.map { it.copy(delayMs = NO_DELAY) })
            }
        }
    }

    private fun publish(servers: List<Server>, updatedAt: Long) {
        val countries = servers.filter { it.countryCode.isNotBlank() }
            .distinctBy { it.countryCode }.map { Country(it.countryCode, it.countryName) }
        _listState.value = ListState(servers, updatedAt, countries)
    }

    private fun load(context: Context) {
        val cache = file(context)
        try {
            val root = JSONObject(cache.openRead().bufferedReader().use { it.readText() })
            val array = root.getJSONArray("servers")
            val parsed = (0 until array.length()).mapNotNull { i ->
                val o = array.optJSONObject(i) ?: return@mapNotNull null
                val host = o.optString("h")
                val port = o.optInt("p")
                if (!VpnGateDirectory.valid(host, port)) return@mapNotNull null
                Server(host, port, countryCode = o.optString("cc"), countryName = o.optString("cn"))
            }.distinctBy { it.key }
            if (parsed.isNotEmpty()) publish(parsed, root.optLong("updated"))
        } catch (_: java.io.FileNotFoundException) {
            // First use.
        } catch (e: Exception) {
            Log.w(TAG, "chain list restore failed: " + e.message)
        }
    }

    private fun save(context: Context, servers: List<Server>, updatedAt: Long) {
        val cache = file(context)
        try {
            val rows = JSONArray()
            servers.forEach {
                rows.put(JSONObject().put("h", it.host).put("p", it.port)
                    .put("cc", it.countryCode).put("cn", it.countryName))
            }
            val data = JSONObject().put("updated", updatedAt).put("servers", rows).toString()
            val stream = cache.startWrite()
            try {
                stream.write(data.toByteArray())
                cache.finishWrite(stream)
            } catch (e: Exception) {
                cache.failWrite(stream)
                throw e
            }
        } catch (e: Exception) {
            Log.w(TAG, "chain list save failed: " + e.message)
        }
    }

    private const val REFRESH_MILLIS = 20L * 60 * 60 * 1000

    /** First open, a manual retry and WorkManager share the same in-flight guard. */
    suspend fun refresh(context: Context, force: Boolean = false): Boolean {
        if (!_fetching.compareAndSet(false, true)) return true
        try {
            return withContext(Dispatchers.IO) {
                if (_listState.value.servers.isEmpty()) load(context)
                val old = _listState.value
                if (!force && old.servers.isNotEmpty() &&
                    System.currentTimeMillis() - old.updatedAtMillis in 0L until REFRESH_MILLIS
                ) return@withContext true

                val servers = fetch()
                _fetchFailed.value = servers.isEmpty()
                if (servers.isEmpty()) return@withContext false

                val now = System.currentTimeMillis()
                synchronized(listLock) {
                    val previous = _listState.value.servers.associateBy { it.key }
                    val merged = servers.map { it.copy(delayMs = previous[it.key]?.delayMs ?: NO_DELAY) }
                    publish(merged, now)
                }
                save(context, servers, now)
                Log.i(TAG, "host list updated: " + servers.size + " servers")
                true
            }
        } finally {
            _fetching.value = false
        }
    }

    private suspend fun fetch(): List<Server> {
        val defaultPort = Config.sstpPort
        for (url in listOf(SSTP_URL, CSV_URL)) {
            // Try the same source through Tor if a network blocks the direct request.
            val proxies = listOfNotNull(Proxy.NO_PROXY, TorSocksBridge.activeTorPort()?.let {
                Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", it))
            })
            for (proxy in proxies) {
                currentCoroutineContext().ensureActive()
                try {
                    val text = download(url, proxy)
                    val parsed = if (url == SSTP_URL) VpnGateDirectory.sstp(text, defaultPort)
                        else VpnGateDirectory.csv(text, defaultPort)
                    if (parsed.isNotEmpty()) return parsed
                    Log.w(TAG, "Empty or invalid directory from $url")
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w(TAG, "Directory $url via " + proxy.type() + " failed: " + e.message)
                }
            }
        }
        return emptyList()
    }

    private fun download(url: String, proxy: Proxy): String {
        val connection = URL(url).openConnection(proxy) as HttpURLConnection
        return try {
            connection.connectTimeout = 8_000
            connection.readTimeout = 12_000
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.setRequestProperty("User-Agent", "DeltaTorX-Android")
            val status = connection.responseCode
            if (status != HttpURLConnection.HTTP_OK) throw IOException("HTTP $status")
            connection.inputStream.bufferedReader(Charsets.UTF_8).use { reader ->
                val buffer = CharArray(8192)
                buildString {
                    while (true) {
                        val count = reader.read(buffer)
                        if (count < 0) break
                        if (length + count > 2 * 1024 * 1024) throw IOException("Directory too large")
                        append(buffer, 0, count)
                    }
                }
            }
        } finally {
            connection.disconnect()
        }
    }

    private fun Server.rank() = if (tested) delayMs else Long.MAX_VALUE

    fun bestServers(exclude: String?, limit: Int): List<Server> =
        listState.value.servers.filter { it.key != exclude && !it.failed }.sortedBy { it.rank() }.take(limit)

    private const val BATCH_SIZE = 4
    private const val PROBE_TIMEOUT_MS = 45_000L

    /** Limit simultaneous full negotiations. Closing the sheet cancels all of them. */
    suspend fun testAll() {
        val pool = listState.value.servers
        val job = currentCoroutineContext().job
        if (pool.isEmpty() || !TorSocksBridge.isRunning() || !testJob.compareAndSet(null, job)) return
        try {
            synchronized(listLock) {
                val old = _listState.value
                _listState.value = old.copy(servers = old.servers.map { it.copy(delayMs = NO_DELAY) })
            }
            AppState.updateChain { it.copy(tested = 0, testTotal = pool.size) }
            val semaphore = Semaphore(BATCH_SIZE)
            withContext(Dispatchers.IO) {
                for (server in pool) launch {
                    semaphore.withPermit {
                        val delay = probeServer(server) ?: FAILED
                        synchronized(listLock) {
                            job.ensureActive()
                            val old = _listState.value
                            val updated = old.servers.map { if (it.key == server.key) it.copy(delayMs = delay) else it }
                            _listState.value = old.copy(servers = updated)
                            AppState.updateChain { it.copy(tested = it.tested + 1) }
                        }
                    }
                }
            }
        } finally {
            AppState.updateChain { it.copy(tested = -1, testTotal = -1) }
            testJob.compareAndSet(job, null)
        }
    }

    /**
     * One full SSTP negotiation against a single server. Returns the measured
     * handshake time in milliseconds, or null when the server refused, timed
     * out or failed anywhere between TCP and IPCP.
     */
    private suspend fun probeServer(server: Server): Long? {
        val negotiated = CompletableDeferred<Unit>()
        val ended = CompletableDeferred<Unit>()

        val params = SstpParams(
            mode = SstpMode.PROBE,
            hostname = server.host,
            port = server.port,
            proxyHostname = "127.0.0.1",
            proxyPort = TorSocksBridge.activeTorPort() ?: return null,
            username = "vpn",
            password = "vpn",
            doVerifyCert = Config.chainVerifyTlsCert
        )
        val sessionScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val bridge = SharedBridge(
            params = params,
            scope = sessionScope,
            builder = null,
            protect = { true },
            log = { line -> Log.d(TAG, "probe ${server.key}: $line") },
            onSessionEnded = { ended.complete(Unit) },
            onNegotiated = { negotiated.complete(Unit) }
        )

        // The clock starts before the first byte: the TCP+SOCKS dial is part of
        // what the user would feel picking this server.
        val startedAt = SystemClock.elapsedRealtime()
        val controller = Controller(bridge).also {
            it.launchJobMain()
        }

        try {
            val success = withTimeoutOrNull(PROBE_TIMEOUT_MS) {
                select<Unit> {
                    negotiated.onAwait { }
                    ended.onAwait { }
                }
                negotiated.isCompleted
            } ?: false

            // The score stops at IPCP. Disconnect and cleanup can take seconds.
            return if (success) SystemClock.elapsedRealtime() - startedAt else null
        } finally {
            withContext(NonCancellable) {
                if (!ended.isCompleted) {
                    if (negotiated.isCompleted) controller.disconnect() else controller.kill()
                    withTimeoutOrNull(2_000L) { ended.await() }
                }
                sessionScope.cancel()
            }
        }
    }
}

/**
 * The daily auto-update of the VPN Gate pool. Runs even when the app is closed,
 * so the list the chain falls back on is never the memory of last week.
 */
class ProxyChainWorker(
    context: Context,
    params: androidx.work.WorkerParameters,
) : androidx.work.CoroutineWorker(context, params) {

    override suspend fun doWork(): androidx.work.ListenableWorker.Result {
        return try {
            if (ProxyChainManager.refresh(applicationContext) || runAttemptCount >= 2) {
                androidx.work.ListenableWorker.Result.success()
            } else {
                androidx.work.ListenableWorker.Result.retry()
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w(TAG, "worker update failed: ${e.message}")
            if (runAttemptCount < 2) {
                androidx.work.ListenableWorker.Result.retry()
            } else {
                androidx.work.ListenableWorker.Result.success()
            }
        }
    }
}
