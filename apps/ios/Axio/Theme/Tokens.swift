import SwiftUI
import UIKit

// The GUI design's token names (axio-gui-design §1), built from iOS system
// colours so light, dark and Increase Contrast come from the system. No
// colour value is written down here: the few tokens the system lacks are
// blends of two system colours, resolved per trait. `TokenContrastTests`
// holds them to the design's contrast rules (§5.1).
enum Tokens {
    // Surfaces
    static let background = UIColor.systemBackground
    static let surface = UIColor.secondarySystemBackground
    static let raised = UIColor.tertiarySystemBackground
    static let sunken = UIColor.tertiarySystemFill
    static let active = UIColor.systemFill

    // Lines
    static let borderSubtle = UIColor.separator
    static let border = UIColor.opaqueSeparator
    static let borderStrong = UIColor.mix(.label, .systemBackground, 0.5)

    // Text
    static let text = UIColor.label
    static let textSecondary = UIColor.mix(.label, .systemBackground, 0.22)
    static let muted = UIColor.mix(.label, .systemBackground, 0.4)
    static let disabled = UIColor.tertiaryLabel
    static let onPrimary = UIColor.systemBackground

    // Accent is for focus, links and work in progress only; it never
    // fills a button or a selected row.
    static let accent = UIColor.mix(.systemIndigo, .label, 0.12)
    static let link = UIColor.mix(.systemIndigo, .label, 0.25)

    // Status: a dot or symbol and a word, the word coloured only when it
    // needs the person.
    static let warning = UIColor.mix(.systemOrange, .label, 0.3)
    static let warningText = UIColor.mix(.systemOrange, .label, 0.45)
    static let warningBackground = UIColor.mix(.systemOrange, .tertiarySystemBackground, 0.86)
    static let warningBorder = UIColor.mix(.systemOrange, .tertiarySystemBackground, 0.55)
    static let danger = UIColor.mix(.systemRed, .label, 0.2)
    static let error = UIColor.mix(.systemRed, .label, 0.3)
    static let success = UIColor.mix(.systemGreen, .label, 0.35)
    static let successText = UIColor.mix(.systemGreen, .label, 0.45)
    static let thinking = UIColor.mix(.systemPurple, .label, 0.3)
    static let info = UIColor.mix(.systemBlue, .label, 0.3)
    /// Never shown alone: an idle row has no dot (§5.1).
    static let idle = UIColor.systemGray
}

extension Color {
    init(token: UIColor) { self.init(uiColor: token) }
}

extension UIColor {
    /// `a` moved toward `b` by `t`, per trait collection, so both modes and
    /// Increase Contrast follow the system colours they come from.
    static func mix(_ a: UIColor, _ b: UIColor, _ t: CGFloat) -> UIColor {
        UIColor { traits in
            let x = a.resolvedColor(with: traits).rgba, y = b.resolvedColor(with: traits).rgba
            return UIColor(red: x.r + (y.r - x.r) * t, green: x.g + (y.g - x.g) * t,
                           blue: x.b + (y.b - x.b) * t, alpha: x.a + (y.a - x.a) * t)
        }
    }

    var rgba: (r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat) {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        getRed(&r, green: &g, blue: &b, alpha: &a)
        return (r, g, b, a)
    }
}

enum Space {
    static let xxs: CGFloat = 2
    static let xs: CGFloat = 4
    static let sm: CGFloat = 6
    static let md: CGFloat = 8
    static let lg: CGFloat = 12
    /// The gutter on phones.
    static let xl: CGFloat = 16
    static let items: CGFloat = 18
}

enum Radius {
    static let sm: CGFloat = 4
    static let md: CGFloat = 6
    static let lg: CGFloat = 8
    static let xl: CGFloat = 12
    static let bubble: CGFloat = 16
}

/// The design's type tokens mapped to Dynamic Type styles, so every size
/// follows the person's text size setting.
enum TypeToken {
    static let heading = Font.title2.weight(.medium)
    static let title = Font.headline
    static let body = Font.body
    static let label = Font.footnote
    static let labelStrong = Font.footnote.weight(.semibold)
    static let mono = Font.system(.footnote, design: .monospaced)
    static let monoAsk = Font.system(.callout, design: .monospaced)
}
