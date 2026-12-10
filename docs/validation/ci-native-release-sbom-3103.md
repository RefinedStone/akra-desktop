# 공개 네이티브 배포판의 Rust 의존성 검사 (#3103)

2026-12-10 KST에 공개 `v1.3.5`의 Linux x64, Windows x64, macOS arm64 배포물을 확인했다. 태그의 소스는 `6559d7e7cd5aac72942ce7cc39d395d14f6cb566`이다. 압축 파일은 각 공개 SHA-256 체크섬과 대조했다. 압축 파일에서 실행 파일 하나를 꺼내 내부 `SHA256SUMS.txt`로 검증했다. 실행 파일은 실행하지 않았다. [배포 자산](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5)

| 대상 | 압축 파일 SHA-256 | 실행 파일 SHA-256 |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | `1a5fea2f4de663b5b9fa063deeeea23d828e4f5e0b8f4d29df93385f7d189715` | `f0e9f51e8e736a16665563d677c32a69dface502f0befc9b93b2c6a257bcbada` |
| `x86_64-pc-windows-msvc` | `496097730bc8b7cb37d6d79759456bc68bf47d5995eaad8e029a1d741ca01eaa` | `c8b637d71e152a78511a1b53bbb4ef172e8dcfee53a0f54bcb6047b0196165b6` |
| `aarch64-apple-darwin` | `d3d4c3c52a430ceb1f4c3610372bfc75fa0698b45e70bc57afdb0db64f3abfb0` | `7d1e1a986b7b94e12e0f3dab2cad397bcd6d2ba3f8f0a8663db69bc18e2f00c3` |

## 실행 파일 검사와 태그의 의존성 그래프

Ubuntu 24.04 x64 WSL2에서 저장소 관리 도구의 고정 바이너리를 사용했다. Syft `1.56.0`의 실행 파일 SHA-256은 `20572660f157af9f9bd4db5541e89f306ad108cdec0376eabd7d682ed98cbf2d`다. 기본 파일 검사와 `cargo-auditable-binary-cataloger`를 지정한 검사를 각각 실행했다. 같은 도구로 태그의 `Cargo.lock`을 읽었을 때 `rust-cargo-lock-cataloger`가 크레이트 312개를 식별했다. 잠금 파일 SHA-256은 `8b39a9eb39c8cec0002d07ca87af73521871a44da93b8be86e61fbee0b994b5f`다.

Windows에서 Cargo `1.95.0`으로 같은 태그의 잠금 파일을 읽었다. 배포 스크립트의 기본 기능 설정과 플랫폼을 적용하고, 일반 의존성 그래프에서 프로시저 매크로 분기를 제외했다. 고유 패키지와 패키지가 선언한 라이선스를 집계했다. Rust 컴파일과 추가 CI 실행은 각각 0회였다. [태그의 빌드 명령](https://github.com/RefinedStone/akra-desktop/blob/6559d7e7cd5aac72942ce7cc39d395d14f6cb566/scripts/package_native_release.sh)

| 실행 형식 | Syft 기본 파일 검사 | Rust 바이너리 카탈로그 | 태그의 일반 의존성 / 라이선스 선언 누락 |
| --- | --- | ---: | ---: |
| Linux ELF x64 | 구성품 0개, 0.590초 | 크레이트 0개, 0.597초 | 130 / 0 |
| Windows PE x64 | PE 구성품 1개, 0.681초 | 크레이트 0개, 0.587초 | 125 / 0 |
| macOS Mach-O arm64 | 구성품 0개, 0.599초 | 크레이트 0개, 0.593초 | 130 / 0 |

세 그래프에 `rusqlite 0.37.0`과 `tokio 1.52.1`이 포함됐다. Linux에서 `linux-raw-sys 0.12.1`, Windows에서 `windows-sys 0.61.2`를 확인했다. 세 archive에는 별도 `LICENSE`, `COPYING`, `THIRD_PARTY_NOTICES` 파일이 없어서 라이선스는 태그에서 해석한 패키지의 선언을 사용했다. [릴리스 라이선스 인수 #2589](https://github.com/RefinedStone/akra-desktop/issues/2589)

```sh
# Use the trusted harness checked out at b7ead57e8d80dcb5674e274dfbc5bdf3c228788b.
node scripts/ci-quality-sbom.mjs install "$BIN"
"$BIN/syft" scan "file:$EXECUTABLE" --config "$CONFIG" -o syft-json
"$BIN/syft" scan "file:$EXECUTABLE" --config "$CONFIG" -o syft-json \
  --override-default-catalogers cargo-auditable-binary-cataloger
"$BIN/syft" scan "file:$RELEASE_SRC/Cargo.lock" --config "$CONFIG" -o syft-json
cargo tree --locked --manifest-path "$RELEASE_SRC/Cargo.toml" --target "$TARGET" \
  --edges normal,no-proc-macro --prefix none --format '{p}|{l}'
```

`$CONFIG`에는 `check-for-app-update: false`를 설정한다. `$RELEASE_SRC`에는 릴리스 태그의 소스를 둔다. 파일 검사 결과는 배포 바이트에서 발견한 구성품이고, Cargo 그래프는 태그가 선언한 빌드 후보의 목록이다. 바이너리에서 확인한 Rust 의존성과 출처 증명, release job의 A/B 비용은 남은 인수 범위다. [#3103](https://github.com/RefinedStone/akra-desktop/issues/3103) · [#3102](https://github.com/RefinedStone/akra-desktop/issues/3102)
