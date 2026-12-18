package dev.bintier.control.domain

enum class AuthMode {
    LOGIN,
    REGISTER,
}

data class AuthFieldErrors(
    val username: String? = null,
    val password: String? = null,
    val confirmPassword: String? = null,
) {
    val hasError: Boolean get() = username != null || password != null || confirmPassword != null
}

object AuthValidation {
    fun validate(
        mode: AuthMode,
        username: String,
        password: String,
        confirmPassword: String,
    ): AuthFieldErrors {
        val cleanUsername = username.trim()
        val usernameError = when {
            cleanUsername.isEmpty() -> "请输入用户名"
            cleanUsername.length > 64 -> "用户名不能超过 64 个字符"
            else -> null
        }
        val passwordError = when {
            password.isEmpty() -> "请输入密码"
            password.length > 128 -> "密码长度不能超过 128 个字符"
            mode == AuthMode.REGISTER && password.length !in 6..128 -> "密码长度需为 6–128 位"
            else -> null
        }
        val confirmError = when {
            mode == AuthMode.LOGIN -> null
            confirmPassword.isEmpty() -> "请再次输入密码"
            confirmPassword != password -> "两次输入的密码不一致"
            else -> null
        }
        return AuthFieldErrors(usernameError, passwordError, confirmError)
    }
}

