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

## 공개 npm 패키지와 GitHub 아카이브 대조

2026년 12월 11일 KST에 `@refinedstone/akra`의 `1.3.5` 래퍼와 3개 플랫폼 tarball을 공개 레지스트리에서 내려받았다. 네 파일의 실제 SHA-512를 `dist.integrity`와 대조했다. 레지스트리 공개 키로 각 `name@version:integrity`의 ECDSA 서명을 검증했다. 네 버전의 메타데이터에는 provenance가 없었다. [npm 공개 메타데이터](https://registry.npmjs.org/@refinedstone%2fakra/1.3.5) · [npm 레지스트리 서명 계약](https://docs.npmjs.com/about-registry-signatures/)

래퍼의 `bin/akra.js`와 선택 의존성 3개를 tarball에서 읽었다. 각 선택 의존성은 같은 패키지명의 플랫폼 전용 버전을 가리켰다. 플랫폼 tarball의 `os`와 `cpu`가 해당 별칭과 일치했다. 3개 tarball에서 실행 파일과 planning skill, `scripts/gh-akra.sh`를 꺼내 위 GitHub 아카이브의 해당 파일과 비교했다. 9개 파일이 모두 바이트 단위로 일치했다.

| npm 버전 | npm tarball SHA-256 | Syft에서 식별한 구성품 | 스캔 |
| --- | --- | --- | ---: |
| `1.3.5` | `23b6560b9237173615795188b148575d591e2208844da9cd6555fc8c294b5d9e` | 0개 | 0.566초 |
| `1.3.5-linux-x64` | `722c21228ccd29cd48c6cfed28f6060a82c74e0278f0b192a003cab3f0e1662d` | 0개 | 0.536초 |
| `1.3.5-win32-x64` | `8dd5da10492d6df7a463d7db4ef134bcdd15973f7e042899db04c3e6dbd35823` | PE 파일 1개. 버전은 `UNKNOWN` | 0.625초 |
| `1.3.5-darwin-arm64` | `bfdf61ff9550fb60f45a9678f177434e3e73a9f483aea21083c7e8e15ceee4d9` | 0개 | 0.564초 |

각 tarball의 일반 파일만 빈 디렉터리에 풀고 Syft 1.56.0으로 `dir:` 검사를 실행했다. 소스 트리와 설치된 `node_modules`를 스캔 경로에 넣지 않았다. 표는 이 로컬 검사에서 관찰한 회당 시간이다. 래퍼의 선택 의존성은 실제 manifest에 있었지만 Syft 결과에 나타나지 않았다. 이 4개 npm tarball에는 라이선스 필드와 독립 고지 파일이 없다. Rust 컴파일, 실행 파일 실행, 게시와 CI 시작은 각각 0회였다. [릴리스 고지 인수 #2589](https://github.com/RefinedStone/akra-desktop/issues/2589)

실제 릴리스 SBOM에는 패키지 manifest에서 확인한 플랫폼 연결과 체크섬을 보존해야 한다. Rust 링크 의존성은 별도 근거가 필요하다. 정식 후보의 SBOM·고지 첨부, 출처 증명과 release A/B는 계속 추적한다. [SBOM #3103](https://github.com/RefinedStone/akra-desktop/issues/3103) · [출처 증명 #3102](https://github.com/RefinedStone/akra-desktop/issues/3102)
