package astl.nomenus.game;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.os.IBinder;

/**
 * 只在 debug 构建里起：把进程养在前台，调试通道才不会因为退到后台被回收。
 *
 * 不做任何业务，只挂一条常驻通知。渲染线程仍然随 Activity 生命周期起停。
 */
public class KeepAlive extends Service {

    private static final String CHANNEL = "debug";
    private static final int ID = 1;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        nm.createNotificationChannel(
                new NotificationChannel(CHANNEL, "debug channel", NotificationManager.IMPORTANCE_MIN));

        Notification n = new Notification.Builder(this, CHANNEL)
                .setContentTitle("nomenus")
                .setContentText("debug channel on 127.0.0.1:" + DebugServer.PORT)
                .setSmallIcon(android.R.drawable.stat_sys_warning)
                .setOngoing(true)
                .build();

        startForeground(ID, n);
        return START_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
