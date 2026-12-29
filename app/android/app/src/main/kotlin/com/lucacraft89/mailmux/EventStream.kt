package com.lucacraft89.mailmux

import android.os.SystemClock
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.net.IDN
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URL
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/**
 * One connection for server-sent events, over HTTP/1.1. By hand: Android's own
 * client refuses a server in the home network that has no https, which the
 * rest of the app allows.
 */
class EventStream(address: String, private val token: String, private val last: Long) {
    private val url = URL(address)

    @Volatile private var socket: Socket? = null
    @Volatile private var closed = false
    private lateinit var input: InputStream

    /** When something last came in (`elapsedRealtime`). */
    @Volatile var heard = SystemClock.elapsedRealtime()
        private set
    /** For how long nothing has. */
    val silent get() = SystemClock.elapsedRealtime() - heard
    private var opened = 0L
    val lasted get() = if (opened == 0L) 0 else heard - opened

    var status = 0
        private set
    var json = false
        private set

    fun open() {
        val tls = url.protocol == "https"
        val host = url.host.removeSurrounding("[", "]").let { if (it.contains(':')) it else IDN.toASCII(it) }
        val port = if (url.port > 0) url.port else url.defaultPort
        val plain = connect(host, port)
        socket = plain
        plain.soTimeout = 30_000
        val s = if (!tls) plain else (SSLSocketFactory.getDefault() as SSLSocketFactory).createSocket(plain, host, port, true).also {
            it as SSLSocket
            it.sslParameters = it.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
            socket = it
            it.startHandshake()
        }
        if (closed) throw IOException("closed")
        val name = (if (host.contains(':')) "[$host]" else host) + if (url.port > 0) ":${url.port}" else ""
        s.getOutputStream().apply {
            write(
                ("GET ${url.file} HTTP/1.1\r\nHost: $name\r\nAuthorization: Bearer $token\r\nAccept: text/event-stream\r\n" +
                    "Cache-Control: no-cache\r\nUser-Agent: Mailmux\r\nLast-Event-ID: $last\r\n\r\n").toByteArray(),
            )
            flush()
        }
        val raw = BufferedInputStream(s.getInputStream())
        status = line(raw)?.split(' ')?.getOrNull(1)?.toIntOrNull() ?: throw IOException("no answer")
        var chunked = false
        while (true) {
            val h = line(raw) ?: throw EOFException()
            if (h.isEmpty()) break
            val value = h.substringAfter(':').trim().lowercase()
            when (h.substringBefore(':').lowercase()) {
                "transfer-encoding" -> chunked = value.contains("chunked")
                "content-type" -> json = value.startsWith("application/json")
            }
        }
        input = if (chunked) Chunks(raw) else raw
        // The server says at least once a minute that it is there.
        s.soTimeout = 150_000
        opened = SystemClock.elapsedRealtime()
        heard = opened
    }

    private fun connect(host: String, port: Int): Socket {
        var failed: IOException? = null
        for (a in InetAddress.getAllByName(host)) {
            if (closed) break
            val s = Socket()
            try {
                socket = s
                s.connect(InetSocketAddress(a, port), 15_000)
                return s
            } catch (e: IOException) {
                s.close()
                failed = e
            }
        }
        throw failed ?: IOException("closed")
    }

    /** The next event with its id. Null: the server ended this. */
    fun next(): Pair<Long?, String>? {
        var id: Long? = null
        val data = StringBuilder()
        while (true) {
            val l = line(input) ?: return null
            heard = SystemClock.elapsedRealtime()
            when {
                l.isEmpty() -> if (data.isNotEmpty()) return id to data.toString()
                l.startsWith("id:") -> id = l.substring(3).trim().toLongOrNull()
                l.startsWith("data:") -> data.append(l.substring(5).removePrefix(" "))
            }
        }
    }

    fun close() {
        closed = true
        runCatching { socket?.close() }
    }

    private class Chunks(private val from: InputStream) : InputStream() {
        private var left = 0L
        private var first = true

        override fun read(): Int {
            if (left == 0L) {
                if (!first) line(from)
                first = false
                left = line(from)?.substringBefore(';')?.trim()?.toLongOrNull(16) ?: return -1
                if (left == 0L) return -1
            }
            left--
            return from.read()
        }
    }

    private companion object {
        const val LONGEST = 64 * 1024

        fun line(from: InputStream): String? {
            val out = ByteArrayOutputStream()
            while (true) {
                val b = from.read()
                if (b < 0) return null
                if (b == '\n'.code) return out.toString("UTF-8").removeSuffix("\r")
                if (out.size() > LONGEST) throw IOException("line too long")
                out.write(b)
            }
        }
    }
}
