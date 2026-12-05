# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.12.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.12.0/axio-aarch64-apple-darwin"
      sha256 "8c9810dc217995cb5422e3d0aa67cf64c29a386c1afec02088fb55812db113c0"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.12.0/axio-x86_64-apple-darwin"
      sha256 "4868c6d4070f14faf361dfdcbb1148b8974469b747fc92b597f1a607d06d20d7"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.12.0/axio-aarch64-unknown-linux-musl"
      sha256 "4fe30abdeca07dabc320b0e78b7e0e69bcdbf3febcc80555e0a54ad1ebfc837e"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.12.0/axio-x86_64-unknown-linux-musl"
      sha256 "b1681e76941bf2f6cd57edf108e96ae6b642b53bed3197e4eb48de4cea129179"
    end
  end

  def install
    bin.install Dir["axio-*"].first => "axio"
    %w[ax axio-full axio-min].each { |name| bin.install_symlink "axio" => name }
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/axio --version")
  end
end
