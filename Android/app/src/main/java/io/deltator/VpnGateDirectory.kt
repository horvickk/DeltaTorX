package io.deltator

import io.deltator.ProxyChainManager.Server
import java.util.Locale

/** Only VPN Gate DDNS names are valid here. Never treat an HTML error page as a list. */
internal object VpnGateDirectory {
    private val host = Regex("""[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.opengw\.net""")
    private val section = Regex("""^===\s*(.+?)\s*\(([A-Za-z]{2})\)""")
    private val code = Regex("[A-Z]{2}")
    private const val MAX_SERVERS = 500

    fun valid(hostname: String, port: Int) = host.matches(hostname) && port in 1..65535

    /** The SSTP collector includes non-standard ports and country sections. */
    fun sstp(text: String, defaultPort: Int): List<Server> {
        val servers = linkedMapOf<String, Server>()
        var country = ""
        var name = ""
        for (raw in text.lineSequence()) {
            val line = raw.trim().removePrefix("\uFEFF").substringBefore('#').trim()
            if (line.isEmpty()) continue
            if (line.startsWith("===")) {
                val header = section.find(line)
                name = header?.groupValues?.get(1)?.trim().orEmpty()
                country = header?.groupValues?.get(2)?.uppercase(Locale.ROOT).orEmpty()
                continue
            }
            val hostname = line.substringBefore(':').lowercase(Locale.ROOT)
            val port = if (':' in line) line.substringAfter(':').toIntOrNull() ?: continue else defaultPort
            if (!valid(hostname, port)) continue
            val server = Server(hostname, port, countryCode = country, countryName = name)
            servers.putIfAbsent(server.key, server)
            if (servers.size == MAX_SERVERS) break
        }
        return servers.values.toList()
    }

    /** The official directory lists candidates, not verified SSTP sessions.
     * Only the fixed fields preceding operator messages and OpenVPN data are needed. */
    fun csv(text: String, defaultPort: Int): List<Server> {
        val servers = linkedMapOf<String, Server>()
        var headerSeen = false
        for (raw in text.lineSequence()) {
            val line = raw.trim().removePrefix("\uFEFF")
            if (!headerSeen) {
                headerSeen = line.startsWith("#HostName,IP,Score,Ping,Speed,CountryLong,CountryShort,")
                continue
            }
            if (line == "*") break
            val fields = line.split(',', limit = 8)
            if (fields.size != 8) continue
            val label = fields[0].trim().lowercase(Locale.ROOT).removeSuffix(".opengw.net")
            val hostname = "$label.opengw.net"
            val country = fields[6].trim().uppercase(Locale.ROOT)
            if (!valid(hostname, defaultPort) || !code.matches(country)) continue
            val server = Server(hostname, defaultPort, countryCode = country, countryName = fields[5].trim())
            servers.putIfAbsent(server.key, server)
            if (servers.size == MAX_SERVERS) break
        }
        return servers.values.toList()
    }
}
