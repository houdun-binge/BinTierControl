package dev.bintier.control.domain

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AuthValidationTest {
    @Test
    fun loginRequiresUsernameAndPassword() {
        val errors = AuthValidation.validate(AuthMode.LOGIN, "  ", "", "")
        assertEquals("请输入用户名", errors.username)
        assertEquals("请输入密码", errors.password)
        assertTrue(errors.hasError)
    }

    @Test
    fun registerRequiresMatchingPasswordWithValidLength() {
        val short = AuthValidation.validate(AuthMode.REGISTER, "alice", "12345", "12345")
        assertEquals("密码长度需为 6–128 位", short.password)
        val mismatch = AuthValidation.validate(AuthMode.REGISTER, "alice", "123456", "123457")
        assertEquals("两次输入的密码不一致", mismatch.confirmPassword)
    }

    @Test
    fun validRegisterPasses() {
        val errors = AuthValidation.validate(AuthMode.REGISTER, " alice ", "123456", "123456")
        assertFalse(errors.hasError)
    }

    @Test
    fun loginDoesNotApplyRegisterPasswordMinimum() {
        val errors = AuthValidation.validate(AuthMode.LOGIN, "alice", "old12", "")
        assertFalse(errors.hasError)
    }
}

