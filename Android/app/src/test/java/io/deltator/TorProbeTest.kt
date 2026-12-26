package io.deltator

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException

class TorProbeTest {
    private val greeting = byteArrayOf(5, 0)
    private val ipv4 = byteArrayOf(5, 0, 0, 1, 0, 0, 0, 0, 0, 0)

    private fun probe(bytes: ByteArray) =
        TorProbe.connect(ByteArrayInputStream(bytes), ByteArrayOutputStream())

    @Test fun connectUsesReplyCodeNotVersion() {
        val sent = ByteArrayOutputStream()
        val result = TorProbe.connect(ByteArrayInputStream(greeting + ipv4), sent)
        assertEquals(0, result)
        assertArrayEquals(byteArrayOf(5, 1, 0, 5, 1, 0, 1, 1, 1, 1, 1, 1, 0xbb.toByte()), sent.toByteArray())
        for (code in 1..8) {
            assertEquals(code, probe(greeting + ipv4.copyOf().apply { this[1] = code.toByte() }))
        }
    }

    @Test fun readsCompleteIpv6AndDomainReplies() {
        assertEquals(0, probe(greeting + byteArrayOf(5, 0, 0, 4) + ByteArray(18)))
        assertEquals(0, probe(greeting + byteArrayOf(5, 0, 0, 3, 2, 97, 98, 0, 80)))
    }

    @Test fun rejectsIncompleteRepliesAndBadGreetings() {
        val ok = greeting + ipv4
        for (n in ok.indices) assertThrows(IOException::class.java) { probe(ok.copyOf(n)) }
        assertThrows(IOException::class.java) { probe(byteArrayOf(5, -1) + ipv4) }
        assertThrows(IOException::class.java) { probe(greeting + byteArrayOf(4, 0, 0, 1)) }
        assertThrows(IOException::class.java) { probe(greeting + byteArrayOf(5, 0, 0, 2)) }
    }
}
