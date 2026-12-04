pluginManagement {
  resolutionStrategy {
    eachPlugin {
      if (requested.id.id == "org.jetbrains.kotlin.plugin.compose") {
        // Resolve the pinned implementation directly; no separate marker lookup.
        useModule("org.jetbrains.kotlin:compose-compiler-gradle-plugin:${requested.version}")
      }
    }
  }
  repositories {
    google {
      content {
        includeGroupByRegex("androidx.*")
        includeGroupByRegex("com\\.android.*")
        includeGroupByRegex("com\\.google.*")
      }
    }
    mavenCentral()
    gradlePluginPortal()
  }
}

dependencyResolutionManagement {
  repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
  repositories {
    google {
      content {
        includeGroupByRegex("androidx.*")
        includeGroupByRegex("com\\.android.*")
        includeGroupByRegex("com\\.google.*")
      }
    }
    mavenCentral()
  }
}

// The build requires an installed JDK 17 (CI provisions it explicitly).
// Avoid an unrelated settings-plugin download before project configuration.

rootProject.name = "NetGo"

include(":app")
