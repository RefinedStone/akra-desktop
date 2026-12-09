# Windows Desktop 패키지의 설치 의존성 검사 (#3103)

2026년 12월 10일 KST에 Desktop `e16b98255b767f6424d0a1575852166893634189`을 Electron 45.5.0 Windows x64 로컬 패키지로 만들었다. Tunnel 리소스는 `139da49dce373a201035af9e4adf92b1bf2580f5` 패키징 실행에서 받았다. 압축 파일의 SHA-256은 `6586f25d2cdfcb9d01a679874656140b11bca0c714776d27477a1d67d6b9fc30`이다. 패키지 모드에서 Tunnel을 설치하고 시험 설정을 저장했다. [Tunnel 패키징 실행](https://github.com/akra-devs/akra-tunnel/actions/runs/48429609774)

## 설치 트리와 비교

Syft 1.56.0 Windows x64로 각각의 실제 설치 `node_modules`를 검사했다. CycloneDX 1.7의 npm PURL을 `npm ls --all --omit=dev --json --long`에서 수집한 설치 의존성 이름과 버전에 대조했다.

| 범위 | SBOM 행 | 고유 PURL | npm 트리 | 누락 | 추가 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Desktop `resources/app/node_modules` | 61 | 61 | 61 | 0 | 0 |
| 묶음의 `manager/node_modules` | 13 | 13 | 13 | 0 | 0 |
| 묶음의 `home/runtime/cokacremote/node_modules` | 104 | 103 | 102 | 0 | 1 |

에이전트의 `content-type@2.1.0`은 `body-parser`와 `type-is` 아래에 한 개씩 들어 있다. Syft가 두 위치를 기록했다. 추가 PURL `benchmark@1.0.0`은 `fast-uri/benchmark/package.json`에서 왔다. 이 파일은 배포 디렉터리에 있고 npm 실행 의존성 트리에는 없다.

## 재현 범위

Windows x64의 설치 트리 세 개에 대해 다음 명령을 실행한다. Tunnel 아카이브는 SHA-256을 확인한 뒤 푼다. 초기 `npm sbom` 시도는 제거된 개발 의존성을 누락으로 보고했다. 비교에는 설치 트리의 `npm ls`를 사용했다.

```sh
syft scan "dir:$NODE_MODULES" --override-default-catalogers javascript-package-cataloger --select-catalogers=-file -o "cyclonedx-json=$OUTPUT"
npm ls --all --omit=dev --json --long
```

이 기록의 범위는 Windows x64의 설치 npm 트리다. Rust 네이티브, Electron과 Node 실행 파일, 다른 배포 플랫폼의 인벤토리 및 #3102의 배포 출처 증명 연결은 남아 있다.
