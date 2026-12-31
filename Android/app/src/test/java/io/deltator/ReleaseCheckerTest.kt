package io.deltator

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReleaseCheckerTest {
    private fun older(a: String, b: String) = ReleaseCatalog.compareVersions(a, b) < 0

    private fun assets(vararg names: String): JSONObject {
        val files = JSONArray()
        for (name in names) {
            files.put(JSONObject().put("name", name).put("browser_download_url", "https://example.org/$name").put("size", 42))
        }
        return JSONObject().put("assets", files)
    }

    @Test fun picksApkByDeviceOrderInsteadOfReleaseOrder() {
        val arm64 = "deltatorx-v1.5.0-arm64-v8a.apk"
        val arm32 = "deltatorx-v1.5.0-armeabi-v7a.apk"
        val all = "deltatorx-v1.5.0-universal.apk"
        val files = assets(arm64, all, arm32)
        assertEquals(Triple(arm32, "https://example.org/$arm32", 42L),
            ReleaseCatalog.pickAsset(files, "1.5.0", listOf("armeabi-v7a")))
        assertEquals(arm64, ReleaseCatalog.pickAsset(assets(arm32, arm64), "1.5.0",
            listOf("arm64-v8a", "armeabi-v7a"))?.first)
        assertEquals(all, ReleaseCatalog.pickAsset(files, "1.5.0", listOf("x86_64"))?.first)
    }

    @Test fun rejectsUnrelatedApksAndRecognizesLegacyNames() {
        val files = assets("deltatorx-v1.5.0-arm64-v8a.apk", "deltatorx-v1.4.1-universal.apk", "other.apk")
        val abis = listOf("armeabi-v7a")
        assertNull(ReleaseCatalog.pickAsset(files, "1.5.0", abis))
        val old = "deltator-1.0.0-armeabi-v7a.apk"
        assertEquals(old, ReleaseCatalog.pickAsset(assets(old), "1.0.0", abis)?.first)
    }

    @Test fun ordersVersions() {
        assertTrue(older("1.0.0", "1.0.1"))
        assertTrue(older("1.0.1", "1.0.2-test1"))
        assertTrue(older("1.0.2-test1", "1.0.2"))
        assertTrue(older("1.0.2-test1", "1.0.2-test2"))
        assertTrue(older("1.0.9", "1.0.10"))
        assertTrue(older("1.9.0", "2.0.0"))
        assertTrue(ReleaseCatalog.compareVersions("v1.0.1", "1.0.1") == 0)
        // the reported bug: a test build must not see 1.0.1 as an update
        assertTrue(!older("1.0.2-test1", "1.0.1"))
    }
}
