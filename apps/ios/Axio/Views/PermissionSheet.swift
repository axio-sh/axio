import SwiftUI

/// The open question, with the core's own options in the core's order.
/// Swiping it away answers nothing: the question stays open on every
/// screen until someone picks an option or the turn ends.
struct PermissionSheet: View {
    @State private var model: PermissionModel
    @Environment(\.dismiss) private var dismiss

    init(model: PermissionModel) { _model = State(initialValue: model) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.lg) {
                if let elsewhere = model.resolvedElsewhere {
                    Label(elsewhere, systemImage: "checkmark.circle")
                        .font(TypeToken.title)
                        .foregroundStyle(Color(token: Tokens.text))
                        .accessibilityIdentifier("resolved-elsewhere")
                        .task {
                            AccessibilityNotification.Announcement(elsewhere).post()
                            try? await Task.sleep(for: .seconds(3))
                            dismiss()
                        }
                } else {
                    content
                }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onDisappear { model.dismissed() }
        .onChange(of: model.closed) { _, closed in
            guard closed, !model.answered else { return }
            // Who answered may arrive just after the question goes; wait a
            // moment so the sheet can say so. With nobody named (the turn
            // ended), there is nothing left to answer.
            Task {
                try? await Task.sleep(for: .milliseconds(400))
                if model.resolvedElsewhere == nil { dismiss() }
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        Text(model.heading)
            .font(TypeToken.heading)
            .foregroundStyle(Color(token: Tokens.text))
            .accessibilityAddTraits(.isHeader)

        if let diff = model.question.diff, model.question.command == nil {
            DiffView(diff: diff)
        } else if let command = model.command {
            Text("$ " + command)
                .font(TypeToken.monoAsk)
                .foregroundStyle(Color(token: Tokens.text))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(Space.lg)
                .background(Color(token: Tokens.sunken), in: RoundedRectangle(cornerRadius: Radius.lg))
                .textSelection(.enabled)
                .accessibilityLabel("Command: \(command)")
        } else {
            Text(model.question.title)
                .font(TypeToken.monoAsk)
                .foregroundStyle(Color(token: Tokens.text))
        }
        Text("in \(model.question.cwd)")
            .font(TypeToken.mono)
            .foregroundStyle(Color(token: Tokens.muted))

        if let note = model.truncatedNote {
            Label(note, systemImage: "exclamationmark.triangle")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.warningText))
        }

        VStack(spacing: Space.sm) {
            ForEach(model.options) { option in
                Button {
                    if model.tap(option) { dismiss() }
                } label: {
                    Text(model.title(option))
                        .font(TypeToken.body)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
                }
                .buttonStyle(.bordered)
                .tint(Color(token: Tokens.text))
                .disabled(!model.selectable(option))
                .overlay {
                    if model.isArmed(option) {
                        Capsule().strokeBorder(Color(token: Tokens.warning), lineWidth: 2)
                    }
                }
                .accessibilityIdentifier("option-\(option.id)")
                .accessibilityHint(hint(option))
            }
            if model.question.inputTruncated || model.options.contains(where: { !model.selectable($0) }) {
                Button { dismiss() } label: {
                    Text("Answer on the computer")
                        .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
                }
                .buttonStyle(.bordered)
                .tint(Color(token: Tokens.text))
            }
        }

        if let error = model.error {
            Text(error)
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.error))
        }

        TimelineView(.periodic(from: .now, by: 5)) { context in
            Text("\(model.asked(now: context.date)) · also shown on the computer")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
        }
        Text("Options that keep allowing ask you to tap twice. Swiping this away leaves the question open.")
            .font(TypeToken.label)
            .foregroundStyle(Color(token: Tokens.muted))
    }

    private func hint(_ o: QOption) -> String {
        if !model.selectable(o) { return "Not available on the phone. Answer it on the computer." }
        return PermissionModel.needsConfirm(o) ? "Asks you to tap again to confirm" : ""
    }
}
