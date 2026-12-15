# 조사 03. 숙박·렌터카·항공 상품 공급(인벤토리) 확보

> 기준일 2026-12-15 · 서브 에이전트 조사 결과. 출처는 대부분 2차 자료이므로 **계약 조건은 공급사에 직접 확인**해야 한다.

## 1. 숙박

- **야놀자(놀유니버스)·여기어때**: 공개 API는 없다. 개별 협상으로 B2B 제휴하는 구조다(예: 일본 애플월드에 숙소 3만 곳 공급).
- **채널매니저 ONDA**(국내 숙박을 확보하는 가장 현실적인 경로)
  - Channel API로 숙소 2.5만~5.4만 곳을 연동할 수 있다.
  - 파트너 계약을 맺으면 API 키가 발급된다. 연동 개발에는 약 1개월이 걸린다.
- **산하정보기술**(야놀자 계열 채널 관리 시스템): 외부 판매채널이 쓸 수 있는 API는 확인하지 못했다.
- **글로벌 공급사**
  - Expedia Rapid: 파트너 계약과 출시 심사를 거쳐야 한다.
  - Hotelbeds: 평가용 키(하루 50회 호출)로 시작해 인증을 받는다.
  - Booking.com Demand API: 어필리에이트 전용이다.
  - Agoda: 어필리에이트 수수료는 4~7%다.
- **모텔 대실**: 글로벌 API에는 대실 개념이 없다. 사실상 **직접 계약 외에는 확보 경로가 거의 없다**(추정).

## 2. 렌터카

- **카모아·제주패스(캐플릭스)**: 공개 API는 없다. 제주 중소업체를 묶는 ERP를 운영하므로 **B2B 제휴 협상**이 현실적이다.
- **롯데렌터카**: 클룩과 API 연동 MOU를 맺은 사례가 있다. SK렌터카는 확인하지 못했다.
- **글로벌**
  - Rentalcars.com: Awin 어필리에이트, 수수료 5~6%.
  - CarTrawler: 파트너십 계약이 필요하다.

## 3. 항공

- **Amadeus Self-Service API는 2026-07-17에 종료**됐다. 이제 Enterprise 계약을 해야 쓸 수 있다.
- **Duffel**: IATA 인증 없이 300개 이상 항공사를 판매할 수 있다(Managed Content). 요금은 약 $3에 거래액의 1%를 더한 수준이며, 접근 요건이 강화됐다는 보도가 있어 확인이 필요하다.
- **Kiwi Tequila**: 초대받은 파트너만 쓸 수 있다.
- **국내 NDC 직접 연동**: 상당한 거래 규모가 필요하다(놀유니버스는 약 40개 항공사와 연동).
- **등록 요건**
  - 국내외여행업: 자본금 3천만원 이상, 보증보험 가입.
  - IATA/BSP: 직접 발권하려면 인증과 보증이 필요하다(보증금 "2억원 이상"이라는 보도가 있으나 공식 수치는 아님).
- **콘솔리데이터(도매)**: 예치금을 맡기고 넷 운임으로 발권을 대행받는다. 예: 마이리얼트립 홀세일 포털. 탑항공이 2018년 폐업한 사례가 있으므로 **콘솔사의 재무 건전성 확인이 필수**다.

## 4. 비즈니스 모델

| 모델 | 장점 | 단점 |
|---|---|---|
| (a) 직접 계약·재고 보유 | 마진 최대, 대실 같은 차별 상품 가능 | 영업·정산·CS 부담이 커서 초기에는 비현실적 |
| (b) API 연동 (머천트/에이전시) | 가격 결정권, 자체 결제와 쿠폰 적용 가능 | 계약·인증 심사, 여행업 등록, 정산 리스크 |
| (c) 어필리에이트·딥링크 | 바로 시작 가능, 리스크 거의 없음 | 수수료 4~6%, 결제와 쿠폰을 통합할 수 없음 |

## 5. 단계별 추천 전략

1. **0~6개월**: 어필리에이트로 시작한다(Agoda/Booking, Rentalcars). 항공은 Duffel이나 콘솔 B2B 포털을 쓴다. 이 기간에 여행업 등록과 보증보험을 진행한다.
2. **6~18개월**
   - 국내 숙박: ONDA Channel API.
   - 해외 숙박: Hotelbeds 또는 Expedia Rapid.
   - 제주 렌터카: 캐플릭스·카모아와 B2B 제휴.
   - 이 단계부터 **자체 결제와 쿠폰 적용**이 가능해진다.
3. **18개월 이후**: 모텔·제주 렌터카를 직접 계약하고, BSP나 NDC를 검토한다.

## 6. 통합 예약 기술 고려사항

- **홀드·확정 방식이 상품마다 다르다**
  - 항공: PNR을 잡아 두고 발권 시한(TTL) 안에 발권한다. 저가 운임은 홀드가 안 되기도 한다.
  - 숙박: 대개 즉시 확정된다.
  - 렌터카: 즉시 확정되거나 수동으로 확정된다.
  - → **되돌리기 가장 어려운 단계(항공 발권)를 마지막에** 한다.
- **사가 패턴**: 단계마다 보상 처리(취소 API)를 정의하고 멱등키, 상태머신, 재시도 큐를 둔다. 보상까지 실패하면 운영자 처리 큐로 넘긴다.
- **취소 규정**: 상품 단위로 저장하고 표시한다. 환불 불가 항목이 섞이면 명확히 고지한다. 쿠폰 할인액을 어느 상품에 배분할지 규칙을 미리 정한다.
- **요금 재확인**: 예약 직전에 요금을 다시 조회해 확인한다.

## 출처

- https://www.phocuswire.com/amadeus-shut-down-self-service-apis-portal-developers
- https://developers.expediagroup.com/rapid/setup/launch-requirements/b2b-standalone
- https://developer.hotelbeds.com/
- https://developers.booking.com/demand
- https://partners.agoda.com/en-us/faq.html
- https://developers.onda.me/en/docs/api/channel/channel-api/
- https://onda.me/en/faq/
- https://byline.network/2026/07/13_29182773-2/
- https://news.mtn.co.kr/article/2026121116560170891
- https://www.venturesquare.net/888093/
- https://www.venturesquare.net/903757/
- https://corporate.cartrawler.com/en-gb/our-proposition/
- https://duffel.com/pricing
- https://media.kiwi.com/articles-and-interviews/better-for-business-kiwi-com-takes-a-new-approach-to-partnerships/
- https://www.hankyung.com/article/202503271827g
- https://www.iata.org/en/services/finance/bsp/
- https://www.venturesquare.net/1030825/
- https://www.kpinews.kr/newsView/1065599688680134
- https://www.law.go.kr (관광진흥법 시행령 별표1)
