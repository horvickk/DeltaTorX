package io.deltator

import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.time.TimeSource

/**
 * Only the coroutine owning the live connection can take a tap. No buffering:
 * taps during a probe or between connections cannot start a second measurement.
 */
internal class PingRequests {
    private val taps = Channel<Unit>(Channel.RENDEZVOUS)

    fun request(): Boolean = taps.trySend(Unit).isSuccess

    /** Serve taps until the next health check, or until this session is cancelled. */
    suspend fun listen(intervalMs: Long? = null, measure: suspend () -> Unit) {
        val start = TimeSource.Monotonic.markNow()
        while (true) {
            if (intervalMs == null) {
                taps.receive()
            } else {
                val remaining = intervalMs - start.elapsedNow().inWholeMilliseconds
                if (remaining <= 0 || withTimeoutOrNull(remaining) { taps.receive() } == null) return
            }
            // A health-check deadline must never cancel a probe already on the wire.
            currentCoroutineContext().ensureActive()
            measure()
        }
    }
}
