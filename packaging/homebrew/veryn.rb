# Generated for v0.0.0-example by packaging/homebrew/generate.sh. Edit veryn.rb.in, not this file.
# EXAMPLE ONLY: the URLs below are not the project release page. Do not install.
class Veryn < Formula
  desc "Reports which authorization checks a code change can still establish"
  homepage "https://github.com/RaunakGengiti2725/veryn."
  version "0.0.0-example"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "https://example.invalid/releases/download/v0.0.0-example/veryn-v0.0.0-example-aarch64-apple-darwin.tar.gz"
      sha256 "39cdcfb2dde3983e74521e183b87efe3f0065d79e172edff52862145c7299033"
    end
    on_intel do
      url "https://example.invalid/releases/download/v0.0.0-example/veryn-v0.0.0-example-x86_64-apple-darwin.tar.gz"
      sha256 "1b1c6647d53cc89a2db0084a4ce1bc4f24949661a13c901750d1ffa9bde2c4c4"
    end
  end

  on_linux do
    on_arm do
      url "https://example.invalid/releases/download/v0.0.0-example/veryn-v0.0.0-example-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "e9bc683f719f0fecec888292d8adbf0d41d9d5fc6f1284eef40871381ad5f1ea"
    end
    on_intel do
      url "https://example.invalid/releases/download/v0.0.0-example/veryn-v0.0.0-example-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a04f38237658d59b5bae032c857a61662ae648f28d0cfec5f61d2885b81c2b99"
    end
  end

  def install
    bin.install "veryn"
    doc.install "docs/install.md"
  end

  test do
    # veryn has no version or help flag: with no arguments it prints its
    # usage lines and exits 64.
    assert_match "usage: veryn analyze", shell_output("#{bin}/veryn 2>&1", 64)
  end
end
