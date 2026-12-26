package io.deltator

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class PingRequestsTest {
    private val vpn = AppState.VpnState(connected = true, pingMs = 57L)
    private val idle = AppState.ChainState()

    @Test fun followsTheActiveConnectionIncludingProxyOnlyAndFailedPings() {
        val socks = AppState.VpnState(socksEndpoint = "socks5://127.0.0.1:9050", pingMs = -1L)
        val chain = idle.copy(status = AppState.ChainStatus.CONNECTED, pingMs = 112L)
        assertSame(AppState.torPings, AppState.pingTarget(vpn, idle)?.requests)
        assertSame(AppState.torPings, AppState.pingTarget(socks, idle)?.requests)
        assertEquals(-1L, AppState.pingTarget(socks, idle)?.ms)
        assertSame(AppState.chainPings, AppState.pingTarget(vpn, chain)?.requests)
        assertEquals(112L, AppState.pingTarget(AppState.VpnState(), chain)?.ms)
        assertSame(AppState.torPings, AppState.pingTarget(vpn, idle.copy(status = AppState.ChainStatus.FAILED))?.requests)
    }

    @Test fun noRequestsWhenStoppedOrChangingTunnels() {
        assertNull(AppState.pingTarget(AppState.VpnState(), idle))
        assertNull(AppState.pingTarget(vpn.copy(stopping = true), idle))
        assertNull(AppState.pingTarget(vpn.copy(reconnecting = true), idle))
        assertNull(AppState.pingTarget(vpn, idle.copy(status = AppState.ChainStatus.CONNECTING)))
        assertNull(AppState.pingTarget(vpn, idle.copy(status = AppState.ChainStatus.STOPPING)))
    }

    @Test fun rapidTapsAreDroppedWhileBusyAndDoNotSurviveDisconnect() = runBlocking {
        val requests = PingRequests()
        val started = CompletableDeferred<Unit>()
        val finish = CompletableDeferred<Unit>()
        var count = 0
        assertFalse(requests.request())
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            requests.listen {
                count++
                started.complete(Unit)
                finish.await()
            }
        }
        assertTrue(requests.request())
        withTimeout(2_000) { started.await() }
        repeat(5) { assertFalse(requests.request()) }
        finish.complete(Unit)
        yield()
        assertEquals(1, count)
        assertTrue(requests.request())
        yield()
        assertEquals(2, count)
        job.cancelAndJoin()
        assertFalse(requests.request())
    }

    @Test fun healthCheckDeadlineDoesNotTriggerAnExtraManualMeasurement() = runBlocking {
        val requests = PingRequests()
        withTimeout(2_000) {
            requests.listen(10L) { error("No tap was sent") }
        }
        assertFalse(requests.request())
    }
}
