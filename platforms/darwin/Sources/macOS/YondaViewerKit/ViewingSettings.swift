import SwiftUI

/// Settings: whether Yonda chooses the picture or the person does, and what they choose.
public struct ViewingSettings: View {
    @AppStorage(PictureChoice.modeKey) private var mode = PictureMode.automatic
    @AppStorage(PictureChoice.sizeKey) private var size = PictureSize.fit
    @AppStorage(PictureChoice.framesKey) private var framesPerSecond = PictureChoice.defaultFrames
    @AppStorage(PictureChoice.megabitsKey) private var megabits = PictureChoice.defaultMegabits
    @AppStorage("showStreamStats") private var showStats = false
    @AppStorage(SharedClipboard.key) private var sharesClipboard = true

    public init() {}

    public var body: some View {
        Form {
            Section {
                Picker("Picture", selection: $mode) {
                    Text("Automatic").tag(PictureMode.automatic)
                    Text("Custom").tag(PictureMode.custom)
                }
                .pickerStyle(.segmented)
                if mode == .custom {
                    Picker("Size", selection: $size) {
                        ForEach(PictureSize.allCases, id: \.self) { Text($0.title).tag($0) }
                    }
                    Picker("Frames a second", selection: $framesPerSecond) {
                        ForEach(PictureChoice.frameRates, id: \.self) { Text("\($0)").tag($0) }
                    }
                    LabeledContent("Bitrate") {
                        Slider(value: $megabits, in: PictureChoice.megabits, step: 1)
                        Text("\(Int(megabits)) Mbit/s")
                            .monospacedDigit()
                            .frame(width: 76, alignment: .trailing)
                    }
                }
            } footer: {
                Text(mode == .automatic
                    ? "Yonda finds what the connection carries and keeps the picture prompt, giving up sharpness and then frames when it has to, and taking them back when it can."
                    : "The picture holds to this whatever the connection does. On a connection that cannot carry it, it stops and starts instead of adjusting.")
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
