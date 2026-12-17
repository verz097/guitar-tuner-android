package dev.guitartuner;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.provider.Settings;
import android.view.WindowManager;

/**
 * Единственная Java-прослойка: NativeActivity поднимает Rust, а здесь живут
 * системные вещи, которым нужен Android-объект Activity — разрешение на
 * микрофон, вибрация, настройки. Вся логика тюнера написана на Rust.
 */
public class MainActivity extends NativeActivity {
    private volatile boolean permissionAnswered = false;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        getWindow().setStatusBarColor(0xFF16161E);
        getWindow().setNavigationBarColor(0xFF16161E);
    }

    public boolean hasMicPermission() {
        return checkSelfPermission("android.permission.RECORD_AUDIO") == 0;
    }

    /** Язык приложения: русский или английский, остальные — английский. */
    public String appLanguage() {
        return getResources().getConfiguration().getLocales().get(0).getLanguage();
    }

    /** Вызывается из Rust; разрешение спрашиваем в UI-потоке. */
    public void requestMicPermission() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                permissionAnswered = false;
                if (checkSelfPermission("android.permission.RECORD_AUDIO") != 0) {
                    requestPermissions(
                        new String[] {"android.permission.RECORD_AUDIO"}, 41);
                } else {
                    permissionAnswered = true;
                }
            }
        });
    }

    /** Ответил ли пользователь на системный запрос (согласием или отказом). */
    public boolean micPermissionAnswered() {
        return permissionAnswered;
    }

    @Override
    public void onRequestPermissionsResult(
            int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == 41) {
            permissionAnswered = true;
        }
    }

    public void buzz(int milliseconds) {
        try {
            Vibrator vibrator = (Vibrator) getSystemService(Context.VIBRATOR_SERVICE);
            if (vibrator == null || !vibrator.hasVibrator()) {
                return;
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vibrator.vibrate(VibrationEffect.createOneShot(milliseconds, 110));
            } else {
                vibrator.vibrate(milliseconds);
            }
        } catch (Exception ignored) {
        }
    }

    public void openAppSettings() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent intent = new Intent(
                        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.fromParts("package", getPackageName(), null));
                    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(intent);
                } catch (Exception ignored) {
                }
            }
        });
    }
}
