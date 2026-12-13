class OpenOmni < Formula
  desc "Fast terminal media downloader and TUI for 1,800+ sites"
  homepage "https://github.com/OpenSelena/open-omni"
  url "https://github.com/OpenSelena/open-omni/archive/refs/tags/v2.0.0.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  license "MIT"

  livecheck do
    url :stable
    regex(/^v?(\d+\.\d+\.\d+)$/i)
  end

  depends_on "rust" => :build
  depends_on "ffmpeg"
  depends_on "gallery-dl"
  depends_on "yt-dlp"

  def install
    system "cargo", "build", "--release", "--locked", "--manifest-path", "Cargo.toml"
    bin.install "target/release/open-omni"
    bin.install_symlink bin/"open-omni" => "openomni"
    bin.install_symlink bin/"open-omni" => "omni"
    bin.install_symlink bin/"open-omni" => "oo"
  end

  test do
    assert_match "Open Omni", shell_output("#{bin}/open-omni --help")
  end
end
