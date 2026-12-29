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
import java.io.IOException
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
        alarm(CHECK_MS)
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
        if (!state.getBoolean(ON, false)) alarm(null)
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
     * connection is dead, or try again: an alarm sees to it.
     */
    private fun check() {
        val s = synchronized(lock) { stream }
        if (s != null && s.silent < DEAD_MS) return alarm(DEAD_MS - s.silent)
        alarm(CHECK_MS)
        awake.acquire(AWAKE_MS)
        // What came in while the phone slept may not have been read yet.
        main.postDelayed({
            synchronized(lock) {
                if (stream === s && (s == null || s.silent >= DEAD_MS)) again()
            }
        }, if (s == null) 0 else 3_000)
    }

    /** Has [check] called in so long. Null: not any more. */
    private fun alarm(wait: Long?) {
        val check = PendingIntent.getBroadcast(this, 0, Intent(this, ConnectionReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
        val alarms = getSystemService(AlarmManager::class.java)
        if (wait == null) return alarms.cancel(check)
        val at = SystemClock.elapsedRealtime() + maxOf(wait, 30_000)
        // On time, which Android allows apps that may use the battery freely.
        // Otherwise it can take it nearly twice as long.
        val exact = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || alarms.canScheduleExactAlarms()
        if (exact && runCatching { alarms.setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, at, check) }.isSuccess) return
        alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, at, check)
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
                alarm(DEAD_MS)
                awake.release()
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
                // The phone must not fall asleep over the first tries, and
                // later ones need the alarm.
                if (kicked || ended) return@synchronized
                if (network != null && fails <= AWAKE_TRIES) {
                    awake.acquire(AWAKE_MS)
                    // Should it do so over a slow one.
                    alarm(AWAKE_MS)
                } else {
                    alarm(wait)
                    awake.release()
                }
                lock.wait(wait)
            }
        }
    }

    private fun off(why: String) {
        Log.i(TAG, "ends: $why")
        state.edit().putBoolean(ON, false).apply()
        main.post { stopSelf() }
    }

    private fun app(vararg what: String) = Headless.run(this, SHOW_MS, *what)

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
        private const val AWAKE_MS = 60_000L
        private const val AWAKE_TRIES = 4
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
