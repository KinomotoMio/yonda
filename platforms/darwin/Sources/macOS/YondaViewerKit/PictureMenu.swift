import SwiftUI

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
struct PictureMenu: View {
    var body: some View {
        Menu("Picture", systemImage: "slider.horizontal.3") {
            PicturePickers().pickerStyle(.inline)
        }
        .menuIndicator(.hidden)
        .help("How often, how large and at what rate the picture is sent")
    }
}
