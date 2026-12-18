package dev.bintier.control.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class KeystoreSessionStore(context: Context) : SessionStore {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private val cipher = KeystoreAesGcm(KEY_ALIAS)

    override fun readToken(): String? {
        val blob = prefs.getString(KEY_TOKEN, null) ?: return null
        val token = cipher.decrypt(blob)
        if (token == null) prefs.edit().remove(KEY_TOKEN).commit()
        return token
    }

    override fun saveToken(token: String) {
        prefs.edit().putString(KEY_TOKEN, cipher.encrypt(token)).commit()
    }

    override fun clear() {
        prefs.edit().remove(KEY_TOKEN).commit()
    }

    private companion object {
        const val PREFS = "bintier_control_secure"
        const val KEY_TOKEN = "session_token"
        const val KEY_ALIAS = "bintier_control_session_key"
    }
}

private class KeystoreAesGcm(private val alias: String) {
    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getEntry(alias, null) as? KeyStore.SecretKeyEntry)?.let { return it.secretKey }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                alias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val body = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(cipher.iv + body, Base64.NO_WRAP)
    }

    fun decrypt(blob: String): String? = runCatching {
        val bytes = Base64.decode(blob, Base64.NO_WRAP)
        if (bytes.size <= IV_LENGTH) return null
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(
            Cipher.DECRYPT_MODE,
            key(),
            GCMParameterSpec(128, bytes.copyOfRange(0, IV_LENGTH)),
        )
        String(cipher.doFinal(bytes.copyOfRange(IV_LENGTH, bytes.size)), Charsets.UTF_8)
    }.getOrNull()

    private companion object {
        const val IV_LENGTH = 12
    }
}

class AndroidDeviceIdentityStore(context: Context) : DeviceIdentityStore {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    @Synchronized
    override fun machineId(): String {
        val existing = prefs.getString(KEY_MACHINE_ID, null)
        if (existing != null && runCatching { UUID.fromString(existing) }.isSuccess) return existing
        val created = UUID.randomUUID().toString()
        prefs.edit().putString(KEY_MACHINE_ID, created).commit()
        return created
    }

    private companion object {
        const val PREFS = "bintier_control_identity"
        const val KEY_MACHINE_ID = "machine_id"
    }
}

enum class ThemeMode {
    SYSTEM,
    LIGHT,
    DARK;

    companion object {
        fun parse(value: String?): ThemeMode = entries.firstOrNull { it.name.equals(value, ignoreCase = true) } ?: SYSTEM
    }
}

class ThemePreferenceStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun read(): ThemeMode = ThemeMode.parse(prefs.getString(KEY_THEME, ThemeMode.SYSTEM.name))

    fun save(mode: ThemeMode) {
        prefs.edit().putString(KEY_THEME, mode.name).apply()
    }

    private companion object {
        const val PREFS = "bintier_control_preferences"
        const val KEY_THEME = "theme_mode"
    }
}

