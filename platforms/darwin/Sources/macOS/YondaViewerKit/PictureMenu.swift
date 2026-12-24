import SwiftUI
import YondaCore

/// What there is to choose of the picture, in settings and over the picture itself.
struct PicturePickers: View {
    @AppStorage(PictureChoice.framesKey) private var framesPerSecond = PictureChoice.defaultFrames
    @AppStorage(PictureChoice.sizeKey) private var size = PictureSize.fit
    @AppStorage(PictureChoice.megabitsKey) private var megabits = 0.0

    var body: some View {
        Picker("Frames a second", selection: $framesPerSecond) {
            ForEach(PictureChoice.frameRates.reversed(), id: \.self) { Text("Up to \($0)").tag($0) }
        }
        Picker("Size", selection: $size) {
            ForEach(PictureSize.allCases, id: \.self) { Text($0.title).tag($0) }
        }
        Picker("Bitrate", selection: $megabits) {
            Text("Automatic").tag(0.0)
            ForEach(PictureChoice.megabits, id: \.self) { Text(verbatim: "\(Int($0)) Mbit/s").tag($0) }
        }
    }
}

/// The same within reach while the picture is looked at: what a choice does is seen at once.
/// Below it is what can be done with the window that is shown.
struct PictureMenu: View {
    let session: Session
    let window: RemoteWindow
    /// Moves it into a window of its own. Nil where it is in one.
    var turnOut: ((WindowInfo) -> Void)?

    private var entries: WindowEntries? {
        window.openWindowInfo.map { window in
            WindowEntries(window: window, managing: session.managing, place: session.hostLabel, openApart: turnOut.map { turnOut in { turnOut(window) } })
        }
    }

    var body: some View {
        Menu("More Actions", systemImage: "ellipsis") {
            PicturePickers().pickerStyle(.inline)
            if let entries, !entries.entries.isEmpty {
                Divider()
                entries
            }
        }
        .menuIndicator(.hidden)
        .help("How the picture is sent, and what can be done with the window")
    }
}
