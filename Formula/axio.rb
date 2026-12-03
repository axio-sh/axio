# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.11.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.11.0/axio-aarch64-apple-darwin"
      sha256 "7e2282db6dea432e42b1bf7ed6c6040ebaca73b64bf7d43a597eea5f0d0e1243"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.11.0/axio-x86_64-apple-darwin"
      sha256 "d8efc86da683e435371c4a15c327fb0bb6e2b21f00d2162f68bd2378eb40e174"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.11.0/axio-aarch64-unknown-linux-musl"
      sha256 "0bf7af58efef6a5d27528c063ac9f60c18dac80350763ae51aa32964196989dc"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.11.0/axio-x86_64-unknown-linux-musl"
      sha256 "cc17fdac443f1ad14fb60015d69a1914ae0f585af47d28d17cf79db22920a2d9"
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
