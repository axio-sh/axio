# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/axio-sh/axio"
  version "0.13.1"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/axio-sh/axio/releases/download/v0.13.1/axio-aarch64-apple-darwin"
      sha256 "6a569a2a5cdc290067631629dff85ad95a2ee013897529f218402e47fb105eff"
    end
    on_intel do
      url "https://github.com/axio-sh/axio/releases/download/v0.13.1/axio-x86_64-apple-darwin"
      sha256 "237c64c31bc261dcdd7e616a10fc0e0ed5f30bbde3a523279c464e0f50a83c70"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/axio-sh/axio/releases/download/v0.13.1/axio-aarch64-unknown-linux-musl"
      sha256 "25e2dce1b0244fb99962a747bbdf8f476ba1fbd0bcc6c3ed582ae18812080f1f"
    end
    on_intel do
      url "https://github.com/axio-sh/axio/releases/download/v0.13.1/axio-x86_64-unknown-linux-musl"
      sha256 "faa4341529885d9e6cf61bb92c27daa850e86baa4920c946e8bb10d79b67ee03"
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
