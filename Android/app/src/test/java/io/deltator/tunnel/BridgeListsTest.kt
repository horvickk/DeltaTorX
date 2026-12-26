package io.deltator.tunnel

import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class BridgeListsTest {
    @Test fun everyTransportHasAnOfflineFallback() {
        val assets = File("src/main/assets/bridges")
        for ((transport, urls) in ParallelTorManager.BRIDGE_SOURCES) {
            val names = ParallelTorManager.bundledAssetNames(transport, urls)
            assertTrue(transport, names.isNotEmpty())
            for (name in names) {
                assertTrue("$transport needs $name", assets.resolve(name).length() > 0L)
            }
        }
    }
}
