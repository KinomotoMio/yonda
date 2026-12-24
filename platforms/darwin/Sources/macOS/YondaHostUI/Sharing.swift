import SwiftUI
import YondaCore
import YondaHostKit

/// Settings: whether this Mac's windows can be seen and controlled from elsewhere, and
/// whether macOS allows it.
package struct SharingSettings: View {
    private let sharing: HostService

    package init(sharing: HostService) {
        self.sharing = sharing
    }

    private var isOn: Binding<Bool> {
        Binding(get: { sharing.isSharing }, set: sharing.setSharing)
    }

    package var body: some View {
        Form {
            Section {
                Toggle(isOn: isOn) {
                    Text("Share this Mac’s windows")
                    Text("Other devices that can sign in to this Mac with ssh can see and control its windows with Yonda.")
                }
                Toggle(isOn: Binding(get: { sharing.keepsAwake }, set: { sharing.keepsAwake = $0 })) {
                    Text("Keep this Mac awake while it is shared")
                    Text("A Mac that is asleep cannot be reached. The display still turns off, and closing the lid still puts it to sleep.")
                }
                .disabled(!sharing.isSharing)
                if let problem = sharing.problem {
                    Label(problem, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.secondary)
                }
            }
            Section {
                PermissionRow(
                    title: "Screen & System Audio Recording", purpose: "To show this Mac’s windows.",
                    granted: sharing.canSeeScreen, request: sharing.requestScreenRecording)
                PermissionRow(
                    title: "Accessibility", purpose: "To click and type in them.",
                    granted: sharing.canControl, request: sharing.requestAccessibility)
            } header: {
                Text("Permissions")
            } footer: {
                Text("macOS asks for these once. A change to Screen & System Audio Recording takes effect when Yonda is reopened.")
            }
            Section {
                LabeledContent("Version", value: coreVersion())
            }
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .fixedSize(horizontal: false, vertical: true)
        .task {
            // The answer changes in System Settings, not here, so keep looking while shown.
            while !Task.isCancelled {
                sharing.refreshPermissions()
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }
}

private struct PermissionRow: View {
    let title: LocalizedStringKey
    let purpose: LocalizedStringKey
    let granted: Bool
    let request: () -> Void

    var body: some View {
        LabeledContent {
            if granted {
                Label("Allowed", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.secondary)
            } else {
                Button("Allow…", action: request)
            }
        } label: {
            Text(title)
            Text(purpose)
        }
    }
}

/// In the toolbar: whether this Mac is shared, and the way to the switch.
package struct SharingButton: View {
    private let sharing: HostService
    private let turnToSharing: () -> Void
    @Environment(\.openSettings) private var openSettings

    /// `turnToSharing` sees to it that the settings open at sharing.
    package init(sharing: HostService, turnToSharing: @escaping () -> Void) {
        self.sharing = sharing
        self.turnToSharing = turnToSharing
    }

    private var needsAttention: Bool {
        sharing.isSharing && !(sharing.canSeeScreen && sharing.canControl)
    }

    package var body: some View {
        Button {
            turnToSharing()
            openSettings()
        } label: {
            if needsAttention {
                // Not a label, which a toolbar shows without its words.
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle")
                    Text("Sharing needs permission")
                }
                .padding(.horizontal, 6)
            } else {
                Label(sharing.isSharing ? "Sharing its windows" : "Not shared", systemImage: sharing.isSharing ? "rectangle.inset.filled.on.rectangle" : "rectangle.on.rectangle")
                    .labelStyle(.iconOnly)
            }
        }
        .help("Choose whether other devices can see this Mac’s windows")
    }
}

/// What the menu bar item says about sharing this Mac.
package struct SharingMenu: View {
    private let sharing: HostService
    private let windowID: String
    private let turnToSharing: () -> Void
    private let quit: () -> Void
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    package init(sharing: HostService, windowID: String, turnToSharing: @escaping () -> Void, quit: @escaping () -> Void) {
        self.sharing = sharing
        self.windowID = windowID
        self.turnToSharing = turnToSharing
        self.quit = quit
    }

    package var body: some View {
        Text(sharing.isSharing ? "Sharing this Mac’s windows" : "This Mac is not shared")
        if sharing.isSharing, !(sharing.canSeeScreen && sharing.canControl) {
            Button("Permission needed…") {
                turnToSharing()
                openSettings()
                NSApp.activate()
            }
        }
        Divider()
        Button("Open Yonda") {
            openWindow(id: windowID)
            NSApp.activate()
        }
        SettingsLink { Text("Settings…") }
        Divider()
        if sharing.isSharing {
            Button("Stop Sharing") { sharing.setSharing(false) }
        }
        Button("Quit Yonda", action: quit)
    }
}
