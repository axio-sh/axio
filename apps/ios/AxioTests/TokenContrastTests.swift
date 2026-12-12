import UIKit
import XCTest
@testable import Axio

/// The GUI design's contrast rules (§5.1) against the tokens as the system
/// resolves them, in both modes: text 4.5:1, symbols that carry a state
/// 3:1, on the window and on cards.
final class TokenContrastTests: XCTestCase {
    private let text: [(String, UIColor)] = [
        ("text", Tokens.text), ("textSecondary", Tokens.textSecondary), ("muted", Tokens.muted),
        ("link", Tokens.link), ("warningText", Tokens.warningText), ("error", Tokens.error),
        ("successText", Tokens.successText), ("thinking", Tokens.thinking), ("info", Tokens.info),
    ]
    private let symbols: [(String, UIColor)] = [
        ("accent", Tokens.accent), ("warning", Tokens.warning), ("danger", Tokens.danger),
        ("success", Tokens.success), ("borderStrong", Tokens.borderStrong),
    ]

    func testTextAndStatusHoldTheirContrast() {
        for style in [UIUserInterfaceStyle.light, .dark] {
            let traits = UITraitCollection(userInterfaceStyle: style)
            for (groundName, ground) in [("background", Tokens.background), ("surface", Tokens.surface)] {
                for (name, color) in text {
                    let r = Self.contrast(color, ground, traits)
                    XCTAssertGreaterThanOrEqual(r, 4.5, "\(name) on \(groundName), \(style == .dark ? "dark" : "light"): \(r)")
                }
                for (name, color) in symbols {
                    let r = Self.contrast(color, ground, traits)
                    XCTAssertGreaterThanOrEqual(r, 3, "\(name) on \(groundName), \(style == .dark ? "dark" : "light"): \(r)")
                }
            }
            let ask = Self.contrast(Tokens.warningText, Tokens.warningBackground, traits)
            XCTAssertGreaterThanOrEqual(ask, 4.5, "the ask card's label, \(style == .dark ? "dark" : "light"): \(ask)")
        }
    }

    static func contrast(_ fg: UIColor, _ bg: UIColor, _ traits: UITraitCollection) -> Double {
        let b = bg.resolvedColor(with: traits).rgba
        let f = fg.resolvedColor(with: traits).rgba
        // Composite a translucent colour over its ground first.
        let over = (r: f.r * f.a + b.r * (1 - f.a), g: f.g * f.a + b.g * (1 - f.a), b: f.b * f.a + b.b * (1 - f.a))
        let l1 = luminance(over.r, over.g, over.b), l2 = luminance(b.r, b.g, b.b)
        return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
    }

    static func luminance(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) -> Double {
        func lin(_ c: CGFloat) -> Double {
            let c = Double(min(max(c, 0), 1))
            return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
}
