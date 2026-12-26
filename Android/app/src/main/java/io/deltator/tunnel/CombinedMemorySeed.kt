package io.deltator.tunnel

import android.content.Context
import io.deltator.util.AppLog as Log

/**
 * Hands a brand-new install a starting set of vetted bridges.
 *
 * A fresh install has no cached lists and no memory yet, so its first connects
 * grind through whatever the collector published that day. This reads one
 * curated list from the APK, saves it as the combined transport's cache so combined
 * mode merges it in at connect time, and seeds the combined memory pool so the
 * combined-memory twin starts warm instead of empty.
 *
 * Only for new users, not updaters: [DeltaTorApp] gates it on the first-run
 * flag, which an upgrading install has long since set.
 */
object CombinedMemorySeed {
    private const val TAG = "CombinedMemorySeed"

    fun seedIfFresh(context: Context) {
        try {
            val body = context.assets.open("CombinedMemory.txt").bufferedReader().use { it.readText() }
            val lines = body.lines().map { it.trim() }
                .filter { it.isNotEmpty() && !it.startsWith("#") }
            if (lines.isEmpty()) {
                Log.w(TAG, "seed file empty")
                return
            }
            // Persist so combined mode merges these in at connect time.
            BridgeStore.saveLines(
                context,
                ParallelTorManager.TRANSPORT_COMBINED,
                lines.joinToString("\n")
            )
            // Seed the combined memory pool so the combined-memory twin starts warm.
            val fingerprints = lines.mapNotNull { BridgeMemory.fingerprintOf(it) }
            BridgeMemory.remember(context, ParallelTorManager.TRANSPORT_COMBINED, fingerprints)
            BridgeStore.refreshMemory(context)
            Log.i(TAG, "seeded ${lines.size} combined bridge(s), ${fingerprints.size} fingerprint(s)")
        } catch (e: Exception) {
            Log.w(TAG, "seed failed: ${e.message}")
        }
    }
}
