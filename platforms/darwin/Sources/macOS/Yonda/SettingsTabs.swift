import Observation
import SwiftUI
import YondaHostKit
import YondaHostUI
import YondaViewerKit

/// Which part of the settings is before the person. The app keeps it, so that whoever leads there
/// can say which one is meant.
@MainActor @Observable
final class SettingsPlace {
    enum Part { case viewing, notifications, sharing }

    var part = Part.viewing
}

struct SettingsTabs: View {
    @Bindable var place: SettingsPlace
    let calls: Calls
    let sharing: HostService

    var body: some View {
        TabView(selection: $place.part) {
            Tab("Viewing", systemImage: "play.display", value: SettingsPlace.Part.viewing) {
                ViewingSettings()
            }
            Tab("Notifications", systemImage: "bell", value: SettingsPlace.Part.notifications) {
                NewsSettings(calls: calls)
            }
            Tab("Sharing", systemImage: "rectangle.on.rectangle", value: SettingsPlace.Part.sharing) {
                SharingSettings(sharing: sharing)
            }
        }
    }
}
