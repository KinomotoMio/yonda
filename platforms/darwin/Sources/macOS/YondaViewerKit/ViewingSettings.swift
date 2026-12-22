import SwiftUI

/// Settings: what the person chooses of the picture, and what goes with it.
public struct ViewingSettings: View {
    @AppStorage("showStreamStats") private var showStats = false
    @AppStorage(SharedClipboard.key) private var sharesClipboard = true

    public init() {}

    public var body: some View {
        Form {
            Section {
                PicturePickers()
            } footer: {
                Text("Yonda finds what the connection carries and keeps the picture prompt: when it has to, it gives up frames beyond thirty, then sharpness, then more frames, and takes them back when it can. A bitrate you choose is held to whatever the connection does, and one that cannot carry it stops and starts.")
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            Section {
                Toggle(isOn: $sharesClipboard) {
                    Text("Copy and paste between Macs")
                    Text("What you copied here goes to the other Mac when you paste in its window, and not before. What you copy in its window comes back here.")
                }
            }
            Section {
                Toggle(isOn: $showStats) {
                    Text("Keep stream statistics in the toolbar")
                    Text("The delay there and back, what is being sent, and the picture’s size and frames a second. Otherwise they show while the pointer is on ⓘ in the toolbar.")
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .fixedSize(horizontal: false, vertical: true)
    }
}
