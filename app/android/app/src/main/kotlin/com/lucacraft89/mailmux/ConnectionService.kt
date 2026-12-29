package com.lucacraft89.mailmux

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import io.flutter.FlutterInjector
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor.DartEntrypoint
import io.flutter.plugin.common.MethodChannel
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * Notifications without another app: keeps a connection to the user's server
 * and has the app show what comes in. Only the connection stays in memory; the
 * app proper (`connectionMain` in push_android.dart) runs while there is
 * something to show.
 */
class ConnectionService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private val lock = Object()
    private val state by lazy { getSharedPreferences(STATE, MODE_PRIVATE) }
    private val awake by lazy {
        getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "mailmux:push").apply { setReferenceCounted(false) }
    }

    // All below under `lock`.
    private var ended = false
    private var kicked = false
    private var renew = false
    private var network: Network? = null
    private var stream: EventStream? = null

    private var shown: Boolean? = null

    private val networks = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) = synchronized(lock) {
            if (n != network) {
                network = n
                again()
            }
        }

        override fun onLost(n: Network) = synchronized(lock) {
            if (n == network) {
                network = null
                again()
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        if (CHANNELS) {
            val channel = NotificationChannel(CHANNEL, getString(R.string.connection_channel), NotificationManager.IMPORTANCE_LOW)
            channel.description = getString(R.string.connection_channel_description)
            channel.setShowBadge(false)
            getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        }
        if (!foreground()) return
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(networks)
        alarm(true)
        thread(name = "connection") { run() }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!foreground()) return START_NOT_STICKY
        when (intent?.action) {
            // Turned on (again): maybe for another server or user.
            RENEW -> synchronized(lock) {
                renew = true
                again()
            }
            CHECK -> check()
        }
        return START_STICKY
    }

    override fun onDestroy() {
        synchronized(lock) {
            ended = true
            again()
        }
        runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(networks) }
        if (!state.getBoolean(ON, false)) alarm(false)
        super.onDestroy()
    }

    /** False: Android does not let it, for now. */
    private fun foreground(): Boolean {
        val n = notice(shown ?: true)
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(NOTICE, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(NOTICE, n)
            }
            true
        } catch (e: IllegalStateException) {
            Log.w(TAG, "not allowed to run: $e")
            stopSelf()
            false
        }
    }

    private fun notice(fine: Boolean): Notification {
        val open = packageManager.getLaunchIntentForPackage(packageName)
            ?.let { PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE) }
        @Suppress("DEPRECATION")
        val builder = if (CHANNELS) Notification.Builder(this, CHANNEL) else Notification.Builder(this).setPriority(Notification.PRIORITY_MIN)
        return builder
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(0xFF228B22.toInt())
            .setContentTitle(getString(if (fine) R.string.connection_fine else R.string.connection_lost))
            .setContentIntent(open)
            .setOngoing(true)
            // Or Android stacks it with others of the app.
            .setGroup(CHANNEL)
            .setShowWhen(false)
            .setLocalOnly(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .build()
    }

    private fun tell(fine: Boolean) = main.post {
        if (shown != fine && !synchronized(lock) { ended }) {
            shown = fine
            getSystemService(NotificationManager::class.java).notify(NOTICE, notice(fine))
        }
    }

    /** With `lock`: ends the connection or the wait there is. */
    private fun again() {
        kicked = true
        lock.notifyAll()
        val s = stream
        stream = null
        // Closing may write to the network.
        if (s != null) thread { s.close() }
    }

    /**
     * Timers stand still while the phone sleeps, so nobody would notice that a
     * connection is dead: an alarm looks at it now and then.
     */
    private fun check() {
        alarm(true)
        synchronized(lock) {
            val s = stream
            if (s != null && SystemClock.elapsedRealtime() - s.heard < DEAD_MS) return
            awake.acquire(30_000)
            again()
        }
    }

    private fun alarm(on: Boolean) {
        val check = PendingIntent.getBroadcast(this, 0, Intent(this, ConnectionReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
        val alarms = getSystemService(AlarmManager::class.java)
        if (on) {
            alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + CHECK_MS, check)
        } else {
            alarms.cancel(check)
        }
    }

    private fun run() {
        var to: Pair<String, String>? = null
        var fails = 0
        while (true) {
            synchronized(lock) {
                if (ended) return
                kicked = false
                if (renew) {
                    renew = false
                    to = null
                    fails = 0
                }
            }
            try {
                if (to == null) {
                    val answer = app("ask") as? Map<*, *> ?: throw IOException("the app did not start")
                    val url = answer["url"] as? String
                    val token = answer["token"] as? String
                    if (url == null || token == null) return off("signed out")
                    to = url to token
                }
                val s = EventStream(to!!.first, to!!.second, state.getLong(LAST, 0))
                synchronized(lock) {
                    if (kicked) return@synchronized
                    stream = s
                }
                if (synchronized(lock) { stream !== s }) continue
                s.open()
                when {
                    s.status == 200 -> {}
                    // The server itself says so, not a proxy in front of it.
                    (s.status == 401 || s.status == 404) && s.json -> return off("the server answered ${s.status}")
                    else -> throw IOException("the server answered ${s.status}")
                }
                tell(true)
                while (true) {
                    val (id, notice) = s.next() ?: break
                    fails = 0
                    awake.acquire(SHOW_MS + 5_000)
                    app("show", notice)
                    // It is told to the server when connecting next.
                    if (id != null) state.edit().putLong(LAST, id).apply()
                    awake.release()
                }
                Log.i(TAG, "the server ended the connection")
            } catch (e: Exception) {
                Log.i(TAG, "no connection: $e")
            }
            synchronized(lock) {
                val s = stream
                stream = null
                if (s != null) thread { s.close() }
                // It was there for a while: not one of many failures.
                if (s != null && s.lasted > 60_000) fails = 0
                fails++
                val wait = if (network == null) CHECK_MS else minOf(FIRST_MS shl minOf(fails - 1, 6), LONGEST_MS)
                if (fails > 2) tell(false)
                if (!kicked && !ended) lock.wait(wait)
            }
        }
    }

    private fun off(why: String) {
        Log.i(TAG, "ends: $why")
        state.edit().putBoolean(ON, false).apply()
        main.post { stopSelf() }
    }

    /** Runs the app without a window for one thing. Null: that failed. */
    private fun app(vararg what: String): Any? {
        val done = CountDownLatch(1)
        var answer: Any? = null
        var engine: FlutterEngine? = null
        main.post {
            runCatching {
                val e = FlutterEngine(this).also { engine = it }
                NoticePictures.register(e.dartExecutor.binaryMessenger)
                MethodChannel(e.dartExecutor.binaryMessenger, "mailmux/connection_app").setMethodCallHandler { call, result ->
                    answer = call.arguments
                    result.success(null)
                    done.countDown()
                }
                e.dartExecutor.executeDartEntrypoint(
                    DartEntrypoint(FlutterInjector.instance().flutterLoader().findAppBundlePath(), "package:mailmux/core/push/push_android.dart", "connectionMain"),
                    what.toList(),
                )
            }.onFailure {
                Log.w(TAG, "the app does not start", it)
                done.countDown()
            }
        }
        done.await(SHOW_MS, TimeUnit.MILLISECONDS)
        main.post { engine?.destroy() }
        return answer
    }

    companion object {
        private const val TAG = "MailmuxConnection"
        private const val CHANNEL = "connection"

        /** Android 8: kinds of notices, and services started for the foreground. */
        private val CHANNELS = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
        private const val NOTICE = 7
        private const val STATE = "connection"
        private const val ON = "on"
        private const val LAST = "last"
        private const val RENEW = "renew"
        private const val CHECK = "check"

        private const val CHECK_MS = 10 * 60_000L
        private const val DEAD_MS = 150_000L
        private const val SHOW_MS = 60_000L
        private const val FIRST_MS = 3_000L
        private const val LONGEST_MS = 3 * 60_000L

        fun isOn(context: Context) = context.getSharedPreferences(STATE, MODE_PRIVATE).getBoolean(ON, false)

        fun turnOn(context: Context) {
            context.getSharedPreferences(STATE, MODE_PRIVATE).edit().putBoolean(ON, true).apply()
            start(context, RENEW)
        }

        fun turnOff(context: Context) {
            context.getSharedPreferences(STATE, MODE_PRIVATE).edit().clear().apply()
            context.stopService(Intent(context, ConnectionService::class.java))
        }

        /** Sees to it that it runs, if it is on. */
        fun check(context: Context) {
            if (isOn(context)) start(context, CHECK)
        }

        private fun start(context: Context, action: String) {
            try {
                val service = Intent(context, ConnectionService::class.java).setAction(action)
                if (CHANNELS) context.startForegroundService(service) else context.startService(service)
            } catch (e: IllegalStateException) {
                // From the background, and Android restricts the app.
                Log.w(TAG, "not allowed to start: $e")
            }
        }
    }
}

/** After the phone starts, after an update of the app, and at the alarms. */
class ConnectionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = ConnectionService.check(context)
}
