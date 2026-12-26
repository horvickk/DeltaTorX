package io.deltator

import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/** A TCP connect through Tor. Only the local SOCKS socket is opened by the app. */
internal object TorProbe {
    private val greeting = byteArrayOf(5, 1, 0)
    // 1.1.1.1:443. No DNS, TLS or HTTP request is needed.
    private val request = byteArrayOf(5, 1, 0, 1, 1, 1, 1, 1, 1, 0xbb.toByte())

    /** Returns the SOCKS5 REP byte. Truncated or malformed replies are not a live tunnel. */
    fun connect(input: InputStream, output: OutputStream): Int {
        val source = DataInputStream(input)
        output.write(greeting)
        output.flush()
        if (source.readUnsignedByte() != 5 || source.readUnsignedByte() != 0) {
            throw IOException("SOCKS5 greeting rejected")
        }
        output.write(request)
        output.flush()
        if (source.readUnsignedByte() != 5) throw IOException("Invalid SOCKS version")
        val reply = source.readUnsignedByte()
        if (source.readUnsignedByte() != 0) throw IOException("Invalid SOCKS reserved byte")
        val addressSize = when (source.readUnsignedByte()) {
            1 -> 4
            3 -> source.readUnsignedByte().also {
                if (it == 0) throw IOException("Empty SOCKS hostname")
            }
            4 -> 16
            else -> throw IOException("Unknown SOCKS address type")
        }
        source.readFully(ByteArray(addressSize + 2))
        return reply
    }
}
