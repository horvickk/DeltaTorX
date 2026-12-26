package io.deltator

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class VpnGateDirectoryTest {
    @Test fun keepsCountryGroupsPortsAndFirstOccurrence() {
        val servers = VpnGateDirectory.sstp("""
            # Generated daily
            === Japan (jp) - 2 servers ===
            Test.OpenGW.Net
            test.opengw.net:443
            test.opengw.net:992  # alternate
            === South Korea (KR) - 1 servers ===
            sample.opengw.net:1969
        """.trimIndent(), 443)
        assertEquals(listOf("test.opengw.net:443", "test.opengw.net:992", "sample.opengw.net:1969"),
            servers.map { it.key })
        assertEquals(listOf("JP", "JP", "KR"), servers.map { it.countryCode })
        assertEquals("South Korea", servers.last().countryName)
    }

    @Test fun rejectsInvalidHostnamesAndPortsWithoutPoisoningTheCache() {
        val invalid = """
            <html>Login required</html>
            404: Not Found
            bad.opengw.net:9999999999999999999999999
            bad.opengw.net:0
            bad.opengw.net:65536
            bad.opengw.net:abc
            127.0.0.1:8080
            bad.opengw.net.evil.example
            user@server.opengw.net
        """.trimIndent()
        assertTrue(VpnGateDirectory.sstp(invalid, 443).isEmpty())
        assertTrue(VpnGateDirectory.csv(invalid, 443).isEmpty())
    }

    @Test fun officialCsvAddsSuffixOnceAndIgnoresProviderPingAndMessages() {
        val rows = """
            *vpn_servers
            #HostName,IP,Score,Ping,Speed,CountryLong,CountryShort,NumVpnSessions,Uptime,TotalUsers,TotalTraffic,LogType,Operator,Message,OpenVPN_ConfigData_Base64
            public-vpn-1,192.0.2.1,100,10,90,Japan,JP,5,0,0,0,2weeks,test,hello,abc
            public-vpn-1.opengw.net,192.0.2.1,100,10,90,Japan,JP,5,0
            broken row
            vpn2,192.0.2.2,100,10,80,United States,US,1,0,0,0,2weeks,test,"text, with commas",abc
            *
        """.trimIndent()
        val servers = VpnGateDirectory.csv(rows, 443)
        assertEquals(listOf("public-vpn-1.opengw.net:443", "vpn2.opengw.net:443"), servers.map { it.key })
        assertEquals(listOf("JP", "US"), servers.map { it.countryCode })
        assertTrue(servers.none { it.tested })
    }
}
