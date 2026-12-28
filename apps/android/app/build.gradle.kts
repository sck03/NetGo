plugins {
  alias(libs.plugins.android.application)
  alias(libs.plugins.compose.compiler)
}

android {
  namespace = "org.netgo.client"
  sourceSets.getByName("test").resources.directories += rootProject.file("../../tests/contracts").path
  sourceSets.getByName("test").resources.directories += rootProject.file("../../assets/i18n").path
  compileSdk { version = release(37) { minorApiLevel = 2 } }
  buildToolsVersion = "37.0.0"
  ndkVersion = "30.0.16248370"
  defaultConfig {
    applicationId = "org.netgo.client"
    minSdk = 31
    targetSdk = 37
    versionCode = providers.gradleProperty("netgoVersionCode").orElse("1").get().toInt()
    versionName = providers.gradleProperty("netgoVersion").orElse(rootProject.file("../../VERSION").readText().trim()).get()
    ndk { abiFilters += "arm64-v8a" }
    externalNativeBuild { cmake { arguments += "-DANDROID_STL=c++_shared" } }
  }

  flavorDimensions += "edition"
  productFlavors {
    create("full") { dimension = "edition"; externalNativeBuild { cmake { arguments += "-DNETGO_FULL=ON" } } }
    create("remote") {
      dimension = "edition"
      applicationId = "org.netgo.remote"
      externalNativeBuild { cmake { arguments += "-DNETGO_FULL=OFF" } }
    }
  }

  buildTypes {
    release {
      isMinifyEnabled = false
    }
  }
  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }
  buildFeatures {
    compose = true
    aidl = false
    buildConfig = false
    shaders = false
  }
  externalNativeBuild { cmake { path = file("src/main/cpp/CMakeLists.txt"); version = "3.31.6" } }

  packaging {
    resources {
      excludes += "/META-INF/{AL2.0,LGPL2.1}"
    }
  }
}

kotlin {
  jvmToolchain(17)
}

dependencies {
  testImplementation("junit:junit:4.13.2")
  testImplementation("org.json:json:20261213")
  val composeBom = platform(libs.androidx.compose.bom)
  implementation(composeBom)

  // Core Android dependencies
  implementation(libs.androidx.core.ktx)
  implementation(libs.androidx.lifecycle.runtime.ktx)
  implementation(libs.androidx.activity.compose)

  // Arch Components
  implementation(libs.androidx.lifecycle.runtime.compose)
  implementation(libs.androidx.lifecycle.viewmodel.compose)

  // Compose
  implementation(libs.androidx.compose.ui)
  implementation(libs.androidx.compose.ui.tooling.preview)
  implementation(libs.androidx.compose.material3)
  // Tooling
  debugImplementation(libs.androidx.compose.ui.tooling)
}
