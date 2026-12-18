import java.net.URI

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

fun validateCenterServer(raw: String): String {
    val trimmed = raw.trim().trimEnd('/')
    val uri = runCatching { URI(trimmed) }.getOrElse {
        throw GradleException("BINTIER_CENTER_SERVER 不是合法的 URL")
    }
    val scheme = uri.scheme?.lowercase()
    if (scheme != "http" && scheme != "https") {
        throw GradleException("BINTIER_CENTER_SERVER 只接受 http:// 或 https://")
    }
    if (uri.host.isNullOrBlank() || uri.rawUserInfo != null || uri.rawQuery != null || uri.rawFragment != null) {
        throw GradleException("BINTIER_CENTER_SERVER 必须只包含协议、主机和可选端口")
    }
    if (uri.path.isNullOrBlank().not() && uri.path != "/") {
        throw GradleException("BINTIER_CENTER_SERVER 不能包含路径")
    }
    return trimmed
}

fun kotlinString(value: String): String = "\"" + value
    .replace("\\", "\\\\")
    .replace("\"", "\\\"") + "\""

val centerServer = validateCenterServer(
    providers.environmentVariable("BINTIER_CENTER_SERVER")
        .orElse(providers.gradleProperty("BINTIER_CENTER_SERVER"))
        .orNull
        ?: throw GradleException("缺少 BINTIER_CENTER_SERVER：请设置为客户端可访问的中心 control-api 地址"),
)

android {
    namespace = "dev.bintier.control"
    compileSdk = 35

    defaultConfig {
        applicationId = "dev.bintier.control"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "b1.0.0"
        buildConfigField("String", "CENTER_SERVER", kotlinString(centerServer))
        buildConfigField("String", "APP_VERSION", "\"b1.0.0\"")
    }

    buildTypes {
        debug {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
        }
        release {
            isMinifyEnabled = false
            manifestPlaceholders["usesCleartextTraffic"] = "false"
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation(platform("androidx.compose:compose-bom:2024.10.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.7.3")
    testImplementation("junit:junit:4.13.2")
    debugImplementation("androidx.compose.ui:ui-tooling")
}

