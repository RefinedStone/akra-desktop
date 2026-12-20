# v1.3.5 공개 배포물과 npm SBOM 검증

2026-12-11에 Windows x64 빌드 26300에서 공개 npm 패키지 4개와 GitHub 네이티브
아카이브 3개를 검증했다. 공개 태그는 `6559d7e7cd5aac72942ce7cc39d395d14f6cb566`을
가리켰다. 네 npm 버전의 레지스트리 `gitHead`가 같은 SHA를 보고했다. SBOM 생성기는
`5e17720e97e5c16569a3fe6d5f3ffaff21bea7f3`의 코드를 사용했다.
[GitHub 릴리스](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5) · [npm 레지스트리](https://registry.npmjs.org/@refinedstone%2fakra/1.3.5)

## 배포 바이트 대조

GitHub 파일 6개의 바이트 수와 SHA-256이 릴리스 API와 일치했다. 각 아카이브는 별도로
게시된 체크섬 파일의 SHA-256도 통과했다. 아카이브 안의 `VERSION.txt`는 버전, 대상,
릴리스 프로필, 바이너리 및 런처 이름과 일치했다. 내부 `SHA256SUMS.txt`는 대상별 일반
파일 10개를 각각 한 번씩 포함했고 모든 체크섬이 일치했다.

npm tarball 4개의 SHA-512가 각 버전의 `dist.integrity`와 일치했다. 각 플랫폼 패키지의
`vendor/<target>/akra/`에 있는 바이너리, `scripts/gh-akra.sh`,
`assets/app-server/skills/akra-planning-queue-mutation/SKILL.md`는 GitHub 자산의
같은 파일과 SHA-256이 일치했다. 세 GitHub 아카이브와 세 npm 플랫폼 패키지에서
`LICENSE` 파일은 발견되지 않았다. 새 후보의 라이선스와 고지 포함 여부는
[#2589](https://github.com/RefinedStone/akra-desktop/issues/2589)에서 확인한다.

| 대상 | 동일한 vendor 파일 | 바이너리 바이트 | 바이너리 SHA-256 |
| --- | ---: | ---: | --- |
| Linux x64 | 3 | 28,569,976 | `f0e9f51e8e736a16665563d677c32a69dface502f0befc9b93b2c6a257bcbada` |
| macOS arm64 | 3 | 26,978,448 | `7d1e1a986b7b94e12e0f3dab2cad397bcd6d2ba3f8f0a8663db69bc18e2f00c3` |
| Windows x64 | 3 | 27,212,288 | `c8b637d71e152a78511a1b53bbb4ef172e8dcfee53a0f54bcb6047b0196165b6` |

## SBOM 검증과 소요 시간

네 보고서의 SHA-256이 각 npm tarball과 일치했다. 같은 입력에서 보고서를 다시 생성해
JSON 바이트가 일치하는지 확인했다. 래퍼의 선택 의존성 세 개가 실제 플랫폼 버전을
가리켰다. 플랫폼 보고서에는 플랫폼 식별자가 있고 선언된 npm 의존성 목록은 비어 있다.
네 보고서는 CycloneDX 1.6 스키마를 통과했다. 일련번호에 잘못된 문자열을 넣은 보고서
네 개는 스키마가 거부했다.
[CycloneDX 1.6 스키마와 참조 스키마](https://github.com/CycloneDX/specification/tree/e833d732337dd33aceb45ff1991f896796f1e5e7/schema)

첫 생성으로 파일 캐시를 채운 뒤 같은 파일에서 AB, BA, AB 순으로 세 쌍을 측정했다.
A는 tarball 읽기와 SHA-512 대조다. B는 그 대조를 포함한 SBOM 생성과 메모리 내 JSON
직렬화다. Node 24.13.0과 Python 3.13.14의 `jsonschema` 4.23.0을 사용했다.
시간에는 다운로드, 스키마 검증, 업로드가 포함되지 않는다.

| npm 버전 | tarball 바이트 | SBOM 바이트 | A/B 3쌍 (ms) |
| --- | ---: | ---: | --- |
| `1.3.5` | 2,639 | 3,245 | 0.1/5.1, 0.1/5.2, 0.1/5.1 |
| `1.3.5-linux-x64` | 20,108,428 | 1,579 | 19.8/70.9, 20.0/73.3, 19.9/68.7 |
| `1.3.5-darwin-arm64` | 19,908,470 | 1,593 | 18.7/64.2, 20.0/67.9, 19.7/66.1 |
| `1.3.5-win32-x64` | 19,648,483 | 1,577 | 18.8/65.6, 19.3/67.4, 19.3/67.5 |

## 재현 입력

임시 디렉터리에서 다음 공개 입력을 받는다. npm은
`npm view "@refinedstone/akra@<version>" dist.tarball dist.integrity gitHead --json`으로
정확한 네 버전의 메타데이터를 조회한다. tarball을 그대로 받은 뒤 `tar -xOf` 또는
Python `tarfile`로 항목을 읽는다. SBOM은
[`releasePackageSbom`](../../npm/scripts/release-package-sbom.mjs)에 tarball 경로,
레지스트리의 `integrity`, `version`, `sourceTag`, `sourceSha`를 전달해 생성한다.

```bash
gh release download v1.3.5 --repo RefinedStone/akra-desktop --pattern 'codex-exec-loop-native-1.3.5-*'
```

```text
SHA-256
npm wrapper        23b6560b9237173615795188b148575d591e2208844da9cd6555fc8c294b5d9e
npm Linux x64      722c21228ccd29cd48c6cfed28f6060a82c74e0278f0b192a003cab3f0e1662d
npm macOS arm64    bfdf61ff9550fb60f45a9678f177434e3e73a9f483aea21083c7e8e15ceee4d9
npm Windows x64    8dd5da10492d6df7a463d7db4ef134bcdd15973f7e042899db04c3e6dbd35823
GitHub Linux x64   1a5fea2f4de663b5b9fa063deeeea23d828e4f5e0b8f4d29df93385f7d189715
GitHub macOS arm64 d3d4c3c52a430ceb1f4c3610372bfc75fa0698b45e70bc57afdb0db64f3abfb0
GitHub Windows x64 496097730bc8b7cb37d6d79759456bc68bf47d5995eaad8e029a1d741ca01eaa
```

이 검증에서 Rust 컴파일, 바이너리 실행, 게시 작업은 각각 0회였다. 네 npm 버전에는
출처 증명이 없으며, 보고서 범위는 패키지의 선언된 npm 의존성이다. Cold 측정, 전체
릴리스 시간, 당시 Rust 빌드 의존성, 정상 릴리스의 서명 발급과 검증은 계속 추적한다.
[#3103](https://github.com/RefinedStone/akra-desktop/issues/3103) · [#3102](https://github.com/RefinedStone/akra-desktop/issues/3102)
