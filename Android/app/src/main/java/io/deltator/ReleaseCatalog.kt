package io.deltator

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID

internal const val REPO = "horvickk/DeltaTorX"
internal const val RELEASES = "https://github.com/$REPO/releases"

internal enum class UpdatePhase { IDLE, DOWNLOADING, FAILED, READY, INSTALLING }

internal enum class InstallAction { WAIT_FOR_DISK, SHOW_UPDATE, REQUEST_PERMISSION, INSTALL }

internal data class UpdateState(
    val release: ReleaseAsset? = null,
    val phase: UpdatePhase = UpdatePhase.IDLE,
    val checking: Boolean = false,
    val bytes: Long = 0,
    val total: Long = 0,
    val error: String = "",
    val checkError: String = ""
) {
    val progress: Float? get() = if (total > 0) (bytes.toFloat() / total).coerceIn(0f, 1f) else null
    val needsAttention: Boolean get() = phase == UpdatePhase.READY || phase == UpdatePhase.FAILED
    val promptKey: String? get() =
        if (release != null && (needsAttention || phase == UpdatePhase.INSTALLING)) "${release.version}/$phase/$error" else null

    fun installAction(token: String, allowed: Boolean): InstallAction = when {
        release == null && checking -> InstallAction.WAIT_FOR_DISK
        phase != UpdatePhase.READY || release?.installToken != token -> InstallAction.SHOW_UPDATE
        !allowed -> InstallAction.REQUEST_PERMISSION
        else -> InstallAction.INSTALL
    }
}

internal data class ReleaseAsset(
    val version: String,
    val name: String,
    val url: String,
    val size: Long,
    val sha256: String = "",
    // A public launcher intent can open the UI, but cannot request installation.
    val installToken: String = UUID.randomUUID().toString()
) {
    fun isComplete(file: File): Boolean {
        if (!file.isFile || file.length() == 0L || (size > 0 && file.length() != size)) return false
        if (sha256.isEmpty()) return true
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buffer)
                if (n < 0) break
                digest.update(buffer, 0, n)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }.equals(sha256, ignoreCase = true)
    }
}

internal object ReleaseCatalog {
    private val versionPattern = Regex("""v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?""")
    private val checksum = Regex("[0-9a-fA-F]{64}")

    /** Only a valid, current (or older) GitHub response means "up to date". */
    fun newer(json: JSONObject, installed: String, abis: List<String>): ReleaseAsset? {
        val tag = json.getString("tag_name")
        require(versionPattern.matches(tag)) { "Invalid release version" }
        val version = tag.removePrefix("v")
        if (compareVersions(installed, version) >= 0) return null
        val (name, url, size) = pickAsset(json, version, abis)
            ?: throw IOException("No compatible APK in $tag yet")
        require(url == "$RELEASES/download/$tag/$name") { "Unexpected APK download address" }
        val files = json.getJSONArray("assets")
        val digest = (0 until files.length()).mapNotNull { files.optJSONObject(it) }
            .first { it.optString("name") == name }.optString("digest")
        val sha = if (digest.startsWith("sha256:")) digest.substringAfter(':') else ""
        require(sha.isEmpty() || checksum.matches(sha)) { "Invalid APK checksum" }
        return ReleaseAsset(version, name, url, size, sha)
    }

    /** The release job publishes the same names and digests on github.com, independently of API quota. */
    fun fromChecksums(text: String, installed: String, abis: List<String>): ReleaseAsset? {
        val pattern = Regex("""([0-9a-fA-F]{64})\s+(deltatorx-(v\d+\.\d+\.\d+)-[a-zA-Z0-9_-]+\.apk)""")
        val files = JSONArray()
        var tag: String? = null
        for (line in text.lineSequence()) {
            val (digest, name, version) = pattern.matchEntire(line.trim())?.destructured ?: continue
            require(tag == null || version == tag) { "Mixed release versions" }
            tag = version
            files.put(JSONObject().put("name", name).put("digest", "sha256:$digest")
                .put("browser_download_url", "$RELEASES/download/$version/$name"))
        }
        requireNotNull(tag) { "Missing APK checksums" }
        return newer(JSONObject().put("tag_name", tag).put("assets", files), installed, abis)
    }

    /** The APK for the first ABI this device supports, universal as fallback. */
    internal fun pickAsset(
        json: JSONObject,
        version: String,
        supportedAbis: List<String>
    ): Triple<String, String, Long>? {
        val assets = json.optJSONArray("assets") ?: return null
        val apks = mutableMapOf<String, Pair<String, Long>>()
        for (i in 0 until assets.length()) {
            val asset = assets.optJSONObject(i) ?: continue
            val name = asset.optString("name")
            if (!name.endsWith(".apk")) continue
            val url = asset.optString("browser_download_url")
            if (url.isNotBlank()) apks[name] = url to asset.optLong("size")
        }
        // deltatorx- is the current name; deltator- is what v1.0.0 shipped as.
        val prefixes = listOf("deltatorx", "deltator")
        val tags = listOf("v$version", version)
        for (abi in supportedAbis + "universal") {
            for (prefix in prefixes) {
                for (tag in tags) {
                    val name = "$prefix-$tag-$abi.apk"
                    apks[name]?.let { (u, s) -> return Triple(name, u, s) }
                }
            }
        }
        return null
    }

    /**
     * Semver-style order: numeric parts first, then a version with a suffix
     * (`1.0.2-test1`) sorts before the same version without one (`1.0.2`).
     *
     * Parts used to be kept only when they were whole numbers, so `2-test1` was
     * dropped and `1.0.2-test1` compared as `1.0` -- older than `1.0.1`, which
     * the updater then offered as an upgrade.
     */
    internal fun compareVersions(a: String, b: String): Int {
        val (na, sa) = splitVersion(a)
        val (nb, sb) = splitVersion(b)
        for (i in 0 until maxOf(na.size, nb.size)) {
            val x = na.getOrElse(i) { 0 }
            val y = nb.getOrElse(i) { 0 }
            if (x != y) return x.compareTo(y)
        }
        return when {
            sa == sb -> 0
            sa.isEmpty() -> 1
            sb.isEmpty() -> -1
            else -> sa.compareTo(sb)
        }
    }

    /** `v1.0.2-test1` -> ([1, 0, 2], "test1"). */
    private fun splitVersion(v: String): Pair<List<Int>, String> {
        val clean = v.trim().removePrefix("v")
        val cut = clean.indexOfFirst { it == '-' || it == '+' }
        val core = if (cut < 0) clean else clean.substring(0, cut)
        val suffix = if (cut < 0) "" else clean.substring(cut + 1)
        return core.split('.').map { part -> part.takeWhile { it.isDigit() }.toIntOrNull() ?: 0 } to suffix
    }
}

/** Only completed APKs and their matching metadata are install candidates. */
internal class ReleaseStore(val directory: File, private val installed: String, private val abis: List<String>) {
    private val metadata = File(directory, "pending.json")

    fun apk(asset: ReleaseAsset) = File(directory, asset.name)

    fun save(asset: ReleaseAsset) {
        directory.mkdirs()
        val item = JSONObject().put("name", asset.name).put("browser_download_url", asset.url)
            .put("size", asset.size)
        if (asset.sha256.isNotBlank()) item.put("digest", "sha256:${asset.sha256}")
        val json = JSONObject().put("tag_name", asset.url.substringBeforeLast('/').substringAfterLast('/'))
            .put("token", asset.installToken).put("assets", JSONArray().put(item))
        val part = File(directory, "pending.json.part")
        part.writeText(json.toString())
        if (!part.renameTo(metadata)) throw IOException("Cannot save update information")
    }

    fun restore(): ReleaseAsset? {
        if (!metadata.isFile) return null
        val json = JSONObject(metadata.readText())
        val asset = ReleaseCatalog.newer(json, installed, abis) ?: return null
        return asset.copy(installToken = json.getString("token").also { require(it.isNotBlank()) })
    }

    fun prune(keep: ReleaseAsset?) {
        directory.listFiles()?.forEach { file ->
            if (keep == null || (file != metadata && file.name != keep.name)) file.delete()
        }
    }
}
