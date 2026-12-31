package io.deltator

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.io.IOException

class UpdateRecoveryTest {
    @get:Rule val folder = TemporaryFolder()
    private val abis = listOf("arm64-v8a", "armeabi-v7a")
    private val name = "deltatorx-v1.5.1-arm64-v8a.apk"
    private val url = "$RELEASES/download/v1.5.1/$name"
    private val sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    private val asset = ReleaseAsset("1.5.1", name, url, 3, sha)
    private fun store(installed: String = "1.5.0") = ReleaseStore(folder.root, installed, abis)

    @Test fun coldStartFindsVerifiedApkAndPreservesNotificationIdentityWithoutNetwork() {
        store().save(asset)
        store().apk(asset).writeText("abc")
        val fresh = store()
        val restored = fresh.restore()!!
        assertEquals(asset, restored)
        assertTrue(restored.isComplete(fresh.apk(restored)))
        assertNotEquals(asset.installToken, ReleaseAsset(asset.version, name, url, 3, sha).installToken)
    }

    @Test fun partialEmptyAndCorruptFilesAreNeverOfferedToAndroid() {
        val store = store()
        store.save(asset)
        val part = File(folder.root, "$name.part").apply { writeText("abc") }
        val apk = store.apk(asset)
        assertFalse(asset.isComplete(apk))
        store.prune(store.restore())
        assertFalse(part.exists())
        assertEquals(asset, store.restore())
        for (contents in listOf("", "a", "abcd", "def")) {
            apk.writeText(contents)
            assertFalse(asset.isComplete(apk))
        }
    }

    @Test fun alreadyInstalledOrSupersededVersionsStopPromptingAndArePruned() {
        store().save(asset)
        store().apk(asset).writeText("abc")
        assertNull(store("1.5.1").restore())
        val upgraded = store("1.6.0")
        upgraded.prune(upgraded.restore())
        assertTrue(folder.root.listFiles()!!.isEmpty())
    }

    @Test fun incompleteOrInvalidReleaseIsNotAConfirmationThatTheDeviceIsUpToDate() {
        val missing = JSONObject().put("tag_name", "v1.5.1").put("assets", JSONArray())
        assertThrows(IOException::class.java) { ReleaseCatalog.newer(missing, "1.5.0", abis) }
        assertNull(ReleaseCatalog.newer(missing, "1.5.1", abis))
        val bad = JSONObject().put("name", name).put("browser_download_url", "https://example.org/$name")
        missing.put("assets", JSONArray().put(bad))
        assertThrows(IllegalArgumentException::class.java) { ReleaseCatalog.newer(missing, "1.5.0", abis) }
        bad.put("browser_download_url", url).put("digest", "sha256:wrong")
        assertThrows(IllegalArgumentException::class.java) { ReleaseCatalog.newer(missing, "1.5.0", abis) }
    }

    @Test fun updatePromptSurvivesFailedCheckAndChangesWhenInstallerNeedsAttention() {
        val ready = UpdateState(asset, UpdatePhase.READY)
        assertNotNull(ready.promptKey)
        assertEquals(ready.promptKey, ready.copy(checking = true).promptKey)
        assertEquals(ready.promptKey, ready.copy(checkError = "Offline").promptKey)
        assertNotEquals(ready.promptKey, ready.copy(error = "Cancelled").promptKey)
        assertNotEquals(ready.promptKey, ready.copy(phase = UpdatePhase.FAILED).promptKey)
        assertNull(ready.copy(phase = UpdatePhase.DOWNLOADING).promptKey)
        assertNull(UpdateState().promptKey)
    }
}
