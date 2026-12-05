# 日本語。キーと { $変数 } は en/cueferry.ftl と同じにする。
lang-name = 日本語

## cueferry/src/config_check.rs

cli-client-id-set-environment-variable = Client ID: 設定済み(環境変数 { $env_var })
cli-client-id-set = Client ID: 設定済み({ $path })
cli-client-id-not-set-put-it = Client ID: 未設定。{ $path } に入れる(権限 600)か、環境変数 { $env_var } で渡してください。作成例: (umask 077; mkdir -p { $dir }; read -rs ID && printf '%s\n' "$ID" > { $path })
cli-client-id-not-set-home-is = Client ID: 未設定。HOME が未設定のため設定ファイルの場所が決まりません。環境変数 { $env_var } で渡してください
cli-client-id-is-empty = Client ID: { $path } が空です
cli-client-id-cannot-read = Client ID: { $path } を読めません
cli-settings-warning-0-is-accessible-to = 設定: 警告: { $path } は他のユーザーも読み書きできます(権限 { $mode })。`chmod { $want } { $path }` を実行してください
cli-settings-is-no-longer-used-soloist = 設定: { $path } は使われません(Soloist の API キーは Soloist が保管します)。削除してかまいません

## cueferry/src/lib.rs

cli-logged-out = ログアウトしました。
cli-logged-in = ログイン済みです。
cli-added-to-queue-uri = キューに追加しました: { $uri }
cli-playing = 再生します。
cli-paused = 一時停止しました。
cli-skipped-to-next-track = 次の曲へ移りました。
cli-went-back-to-previous-track = 前の曲へ移りました。
cli-seeked-to-seconds-s = { $seconds } 秒へ移動しました。
cli-volume-set-to-volume = 音量を { $volume }% にしました。
cli-shuffle-is-on = シャッフルをオンにしました。
cli-shuffle-is-off = シャッフルをオフにしました。
cli-repeat-set-to = リピートを { $mode } にしました。
cli-switched-playback-device-to-name = 再生先を { $name } に切り替えました。
cli-cueferryd-connected-version-generation = cueferryd: 接続できました(バージョン { $version }、世代 { $generation })
cli-login-ok = ログイン: 済み
cli-login-not-logged-in-run-cueferry = ログイン: 未ログイン(`cueferry login` を実行してください)
cli-login-cannot-determine-state = ログイン: 状態を確認できません: { $reason }
cli-permissions-some-are-missing-run-cueferry = 権限: 足りないものがあります({ $missing })。`cueferry login` をやり直してください
cli-inactive = (非アクティブ)
cli-playback-backend-connected-device-inactive = 再生バックエンド: 接続中 [{ $device }]{ $inactive }
cli-playback-backend-not-connected-start-soloist = 再生バックエンド: 未接続(Soloist を起動してください)
cli-soloist-process-managed-by-cueferryd-running = Soloist プロセス: cueferryd が管理しています(実行中)
cli-soloist-process-another-soloist-is-using = Soloist プロセス: 別に起動された Soloist が、同じデータディレクトリを使っています(それを利用します)
cli-soloist-process-crashed-waiting-to-restart = Soloist プロセス: 落ちたため再起動を待っています{ $reason }
cli-soloist-process-exited-because-build-expired = Soloist プロセス: ビルドが失効して終了しました(終了コード 10)。新しいビルドに更新してください
cli-soloist-build-has-expired-expired-exp = Soloist: ビルドが失効しています(期限 { $exp })。新しいビルドに更新してください
cli-soloist-warning-days-days-left-expires = Soloist: 警告: 期限まで あと { $days } 日(期限 { $exp })。早めに新しいビルドへ更新してください
cli-soloist-days-days-left-expires-exp = Soloist: 期限まで あと { $days } 日(期限 { $exp })
cli-soloist-could-not-read-version-expiry = Soloist: バージョンを読めませんでした(期限は不明)
cli-what-requires-yes-operation-cannot-be = { $what }には --yes が必要です(元に戻せない操作のため)。
cli-error = エラー:{ " " }
cli-added = 追加しました。
cli-removing-from-playlist = プレイリストからの削除
cli-removed = 削除しました。
cli-moved = 移動しました。
cli-deleting-playlist = プレイリストの削除
cli-playlist-deleted = プレイリストを削除しました。
cli-public = 公開
cli-private = 非公開
cli-created-vis = 作成しました: { $name } ({ $vis }) { $uri }
cli-next-page-after = 続き: --after { $a }
cli-saved-to-your-library = ライブラリに保存しました。
cli-removing-from-library = ライブラリからの削除
cli-removed-from-your-library = ライブラリから外しました。
cli-no-playlists = プレイリストがありません。
cli-visibility-unknown = 公開設定不明
cli-count-tracks-vis-id = { $number }. { $name } ({ $count } 曲, { $vis }{ $collaborative }{ $unreadable }) id={ $id }
cli-in-total = 全 { $u64 } 件
cli-in-total-2 = 全 { $as_u64 } 件
cli-in-total-offset-offset = 全 { $as_u64 } 件(開始位置 { $offset })
cli-nothing-matches-name = 「{ $name }」に一致するものがありません。
cli-search-result-has-no-uri = 検索結果に URI がありません
cli-playing-title-d = 再生します: { $title } — { $detail }
cli-playing-title = 再生します: { $title }
cli-nothing-is-playing = 再生していません。
cli-on = オン
cli-off = オフ
cli-vol = 音量 { $volume }%
cli-shuffle = シャッフル
cli-repeat = リピート
cli-queue-is-empty = キューは空です。
cli-no-results = 見つかりませんでした。
cli-no-devices = デバイスがありません。
cli-no-volume-control = 音量なし
cli-cannot-connect-to-cueferryd-start-cueferryd = cueferryd に接続できません。cueferryd を起動してください。
cli-outcome-is-unknown-it-may-have = 結果が不明です。実行された可能性があるため、状態を確認してから再実行してください。
cli-log-in-with-cueferry-login = `cueferry login` でログインしてください。
cli-if-permission-scope-is-missing-run = 権限(スコープ)が足りない場合は、`cueferry login` をやり直すと、必要な権限を再度承認できます。
cli-opened-browser-approve-request-on-spotify = ブラウザを開きました。Spotify で承認してください。
cli-xdg-runtime-dir-is-not-set = XDG_RUNTIME_DIR が未設定です
cli-could-not-open-browser-open-url = ブラウザを開けませんでした。次のファイルの URL をブラウザで開いてください:
cli-cannot-hand-over-url-e = URL を渡せません: { $e }
cli-logged-in-2 = ログインしました。
cli-login-failed = ログインに失敗しました
cli-login-attempt-was-lost-cueferryd-may = ログインの試行が失われました(cueferryd が再起動した可能性があります)。もう一度 `cueferry login` を実行してください。
cli-timed-out-waiting-for-login-to = ログインの完了を待ちきれませんでした
cli-unknown-cause = 原因不明
cli-collaborative = , 共同編集
cli-contents-not-readable = , 中身は読めません

## cueferry/src/main.rs

cli-error-xdg-runtime-dir-is-not = エラー: XDG_RUNTIME_DIR が未設定です(CUEFERRY_SOCKET でソケットを指定できます)

## cueferry/src/tui/app.rs

cli-tracks = 曲
cli-albums = アルバム
cli-artists = アーティスト
cli-playlists = プレイリスト
cli-error-e = エラー: { $e }
cli-cannot-get-devices-e = デバイスを取得できません: { $e }
cli-cannot-get-playlists-e = プレイリストを取得できません: { $e }
cli-playlist-name = プレイリスト: { $name }
cli-album-name = アルバム: { $name }
cli-artist-name = アーティスト: { $name }
cli-saved-albums = 保存したアルバム
cli-followed-artists = フォロー中のアーティスト
cli-recently-played = 最近再生した曲
cli-only-tracks-can-be-used-here = 対象にできるのは、曲のみです
cli-no-track-is-selected = 曲を選んでいません
cli-nothing-is-playing-2 = 再生中の曲がありません
cli-no-playlist-to-add-to-it = 追加できるプレイリストがありません(取得中かもしれません)
cli-no-results-2 = 見つかりませんでした
cli-search-failed-e = 検索に失敗しました: { $e }
cli-searching = 検索中…
cli-is-already-playback-device = { $name } は、すでに再生先です
cli-cannot-be-controlled-restricted = { $name } は制御できません(制限あり)
cli-switching-playback-device-to = 再生先を { $name } に切り替えます…
cli-only-first-rows-can-be-chosen = 先頭から { $rows } 曲目までしか選べません。`n` で進めてください
cli-skipping-ahead-to = 「{ $name }」まで進みます…
cli-this-playlist-s-contents-are-not = このプレイリストは中身は読めません(他人のもの)。再生します
cli-this-kind-cannot-be-played = この種類は、再生できません
cli-only-tracks-can-be-added-to = キューに追加できるのは、曲のみです

## cueferry/src/tui/mod.rs

cli-unreadable-reply = 応答が読めません
cli-too-many-operations-in-flight-wait = 操作が混み合っています。少し待ってください
cli-switched-playback-device-to-name-2 = 再生先を { $name } に切り替えました
cli-added-to-your-favorites = お気に入りに追加しました
cli-removed-from-your-favorites = お気に入りから外しました
cli-playing-chosen-track = 選んだ曲を再生しています
cli-added-to-name = 「{ $name }」に追加しました
cli-added-to-queue = キューに追加しました
cli-cannot-use-keys-conf-using-default = keys.conf を使えません(初期のキーを使います): { $e }

## cueferry/src/tui/ui.rs

cli-add-to-playlist = { " " }「{ $title }」を追加するプレイリスト{ " " }
cli-no-playlist-to-add-to = 追加できるプレイリストがありません
cli-search = 確定
cli-cancel = 取消
cli-kind = 種別
cli-select = 選択
cli-quit = 終了
cli-add = 追加
cli-search-2 = 検索
cli-back = 戻る
cli-play = 再生
cli-queue = キュー追加
cli-open = 開く(プレイリスト/アルバム/アーティスト)
cli-open-play = 開く/再生
cli-albums-artists-history = アルバム/アーティスト/履歴
cli-play-here = この機器で再生
cli-skip-to-this = この曲まで進めて再生
cli-favorite = お気に入り
cli-to-playlist = プレイリストへ
cli-tabs = タブ切替
cli-move = 移動
cli-language = 言語
cli-play-pause = 再生/停止
cli-next = 次の曲
cli-prev = 前の曲
cli-volume = 音量
cli-seek = シーク
cli-shuffle-2 = シャッフル
cli-repeat-2 = リピート
cli-not-playing = (再生していません)
cli-repeat-context = リピート:コンテキスト
cli-repeat-track = リピート:1曲
cli-repeat-off = リピート:なし
cli-inactive-2 = { " " }(非アクティブ)
cli-icon-volume-shuffle-repeat-active = { $icon } 音量 { $volume }%  シャッフル:{ $shuffle }  { $repeat }  [{ $device_name }]{ $active }
cli-1-search = 1 検索
cli-2-queue = 2 キュー
cli-3-library = 3 ライブラリ
cli-4-devices = 4 デバイス
cli-press-to-search = `/` で検索します
cli-restricted = { "  " }[制限あり]
cli-no-devices-2 = デバイスがありません
cli-queue-cannot-be-shown-while-playing = 他のデバイスで再生中は、キューを表示できません
cli-queue-is-empty-2 = キューは空です
cli-n-tracks = { $name } ({ $n } 曲)
cli-play-only = { "  " }[再生のみ]
cli-no-playlists-2 = プレイリストがありません
cli-switches-kind = { "  " }[ ] で種別を切り替え
cli-disconnected-cannot-connect-to-cueferryd-display = [切断] cueferryd に接続できません。表示は古い情報です{ " " }
cli-soloist-not-connected = [Soloist 未接続]{ " " }

## cueferry-core/src/api.rs

core-login-required = ログインが必要です
core-authentication-failed-log-in-again = 認証に失敗しました。再ログインしてください
core-not-allowed-403-m = 許可されていません(403): { $message }
core-no-active-playback-device = アクティブな再生デバイスがありません
core-not-found-404 = 見つかりません(404)
core-input-format-is-invalid = 入力の形式が正しくありません
core-app-s-quota-is-exceeded-quota = アプリの利用枠を超えました(QUOTA_EXCEEDED)。時間をおいてください
core-too-many-requests-retry-in-s = リクエストが多すぎます。{ $seconds } 秒後に再試行してください
core-too-many-requests-wait-while = リクエストが多すぎます。しばらくしてください
core-spotify-server-error-http-s = Spotify のサーバーエラー(HTTP { $status })
core-communication-failed-m = 通信に失敗しました: { $message }
core-outcome-is-unknown-it-may-have = 結果が不明です(実行された可能性があります)
core-unexpected-response-m = 想定外の応答です: { $message }
core-rejected-http-status-message = 拒否されました(HTTP { $status }): { $message }
core-cannot-use-token-store-keyring = トークンの保存先(キーリング)を使えません
core-cannot-reach-spotify-auth-server = Spotify の認証サーバーに届きません
core-missing-user-id = ユーザー ID がありません
core-missing-items = items がありません
core-cannot-read-playlist = プレイリストを読めません
core-not-array = 配列ではありません
core-missing-devices = devices がありません
core-missing-snapshot-id = snapshot_id がありません

## cueferry-core/src/auth.rs

core-refresh-task-was-interrupted = 更新タスクが中断されました
core-refresh-did-not-finish-in-time = 更新が期限内に終わりませんでした

## cueferry-core/src/loopback.rs

core-authorization-did-not-complete-in-time = 期限内に認可が完了しませんでした
core-authorization-was-denied-e = 認可が拒否されました({ $e })
core-i-o-error-m = 入出力エラー: { $message }
core-could-not-read-request-empty-connection = 要求を読み取れませんでした(空の接続、または期限切れ)
core-denied-e = { $line }: 拒否 ({ $e })
core-wrong-path = { $line }: パスが違う
core-wrong-method = { $line }: メソッドが違う
core-state-mismatch = state が一致しない
core-missing-state = state がない
core-missing-code = code がない
core-malformed = 形式が不正
core-request-line-is-too-long = リクエスト行が長すぎます

## cueferry-core/src/store.rs

core-cannot-use-keyring-m = キーリングを使えません: { $message }
core-cannot-read-saved-tokens-m = 保存されたトークンを読めません: { $message }
core-invalid-json-format = JSON の形式が不正です

## cueferry-core/src/token.rs

core-authorization-is-invalid-invalid-grant-d = 認可が無効です(invalid_grant): { $detail }
core-rejected-error-description = 拒否されました({ $error }): { $description }
core-no-refresh-token = refresh token がありません

## cueferry-proto/src/client.rs

proto-cannot-connect-to-cueferryd-m = cueferryd に接続できません: { $message }
proto-communication-error-m = 通信エラー: { $message }
proto-protocol-error-m = プロトコルエラー: { $message }
proto-invalid-usage = 使い方が正しくありません
proto-unknown = 不明
proto-connection-was-lost = 接続が切れました
proto-request-is-too-large = 要求が大きすぎます
proto-protocol-version-mismatch = プロトコル版が違います
proto-cannot-parse-error-response = エラー応答を解釈できません
proto-missing-result = result がありません
proto-connection-was-closed = 接続が閉じられました
proto-cannot-parse-response = 応答を解釈できません
proto-no-response-to-subscription = 購読の応答がありません
proto-not-connected = 接続していません

## cueferry-proto/src/lib.rs

proto-frame-is-too-large = フレームが大きすぎます
proto-frame-was-cut-off = フレームが途中で切れました

## cueferryd/src/daemon.rs

d-index-must-be-integer-from-0 = index は 0〜{ $u64 } の整数で指定してください
d-uri-must-be-string = uri は文字列で指定してください
d-playback-state-is-not-available-so = 再生状態を取得できないため、キューの曲を確認できません
d-queue-has-changed-or-is-not = キューが更新されたか、まだ読み込まれていません。もう一度選んでください
d-msg-stopped-after-done-of-total = { $msg }({ $done } / { $total } 曲分で止まりました。途中までです。状態を確認してください)
d-playback-backend-is-not-configured = 再生バックエンドが未構成です
d-cannot-reach-spotify-auth-server-check = Spotify の認証サーバーに届きません(通信を確認してください)
d-cannot-use-token-store-keyring-check = トークンの保存先(キーリング)を使えません(ロックを確認してください)
d-api-client-is-not-configured = API クライアントが未構成です
d-cannot-use-token-store = トークンの保存先を使えません
d-key-is-required = { $key } が必要です
d-id-is-required = id が必要です
d-uris-is-required-array = uris が必要です(配列)
d-uris-must-be-array-of-strings = uris は文字列の配列です
d-key-must-be-integer-of-0 = { $key } は 0 以上の整数にしてください
d-key-must-be-string = { $key } は文字列にしてください
d-invalid-kind = kind が不正です
d-login-is-not-configured = ログインが未構成です
d-cannot-start-listening-for-login-is = ログインの待ち受けを開始できません(ポート使用中?): { $message }
d-uri-must-be-spotify-track-episode = uri は spotify:track|episode|album|artist|playlist|show:... にしてください
d-position-ms-is-required = position_ms が必要です
d-volume-must-be-0-100 = volume は 0〜100 です
d-delta-must-be-integer-from-100 = delta は -100〜100 の整数です
d-volume-cannot-be-changed-because-current = 現在の音量を取得できないため、音量を変えられません
d-specify-exactly-one-of-volume-and = volume か delta のどちらか1つを指定してください
d-enabled-is-required = enabled が必要です
d-mode-must-be-off-context-track = mode は off / context / track です
d-msg-repeat-change-is-only-partly = { $msg }(リピートの切り替えが途中までです。状態を確認してください)
d-no-device-with-that-name = その名前のデバイスがありません
d-that-device-cannot-be-controlled-restricted = そのデバイスは制御できません(制限あり)
d-multiple-devices-have-same-name-rename = 同じ名前のデバイスが複数あります。名前を変えるか、片方を切断してください
d-cannot-get-device-id = デバイスの ID を取得できません
d-this-playlist-s-contents-cannot-be = このプレイリストの中身は取得できません。Spotify の仕様で、自分が所有または共同編集するものだけ取得できます。再生はできます: cueferry play spotify:playlist:{ $id }
d-from-is-required = from が必要です
d-to-is-required = to が必要です
d-count-must-be-1-or-more = count は 1 以上にしてください
d-to-is-too-large = to が大きすぎます
d-specify-public-explicitly-true-or-false = public(true か false)を明示してください
d-unsupported-method = 未対応のメソッドです

## cueferryd/src/login.rs

d-cannot-save-tokens = トークンを保存できません
d-login-process-ended-abnormally = ログイン処理が異常終了しました
d-authorization-was-denied = 認可が拒否されました({ $c })
d-failed-to-listen-for-login = ログインの待ち受けに失敗しました
d-authorization-code-is-invalid-invalid-grant = 認可コードが無効です(invalid_grant)
d-token-exchange-was-rejected = トークンの交換が拒否されました({ $error })
d-cannot-reach-auth-server = 認証サーバーに届きません
d-unexpected-response-from-auth-server = 認証サーバーの応答が想定外です

## cueferryd/src/main.rs

d-home-is-not-set = HOME が未設定です
d-home-is-not-set-cueferry-client = HOME が未設定です(CUEFERRY_CLIENT_ID でも渡せます)
d-cannot-read-reason-cueferry-doctor-shows = { $path } を読めません: { $reason }(`cueferry doctor` で手順を確認できます)
d-is-empty = { $path } が空です
d-cueferryd-mpris-is-disabled-cueferry-mpris = cueferryd: MPRIS は無効です(CUEFERRY_MPRIS)
d-cueferryd-mpris-started = cueferryd: MPRIS を開始しました({ $mpris })
d-cueferryd-cannot-start-mpris-continuing-e = cueferryd: MPRIS を開始できません(続行します): { $e }
d-cueferryd-mpris-startup-timed-out-continuing = cueferryd: MPRIS の開始が時間切れです(続行します)
d-cueferryd-started-generation-generation = cueferryd: 起動しました(世代 { $generation })
d-cueferryd-stopped = cueferryd: 終了しました
d-cueferryd-error-e = cueferryd: エラー: { $e }

## cueferryd/src/mpris.rs

d-operation-was-interrupted-e = 操作が中断されました: { $e }

## cueferryd/src/runtime.rs

d-runtime-directory-is-not-safe-m = 実行時ディレクトリが安全ではありません: { $message }
d-socket-path-is-not-safe-m = ソケットのパスが安全ではありません: { $message }
d-cueferryd-is-already-running = cueferryd はすでに起動しています
d-not-directory-e-g-symbolic-link = ディレクトリではない(シンボリックリンクなど)
d-wrong-owner = 所有者が違う
d-permissions-are-not-0700 = 権限が 0700 ではない
d-not-socket-or-file-owned-by = ソケットではない、または他人のファイルがある

## cueferryd/src/server.rs

d-response-is-too-large = 応答が大きすぎます
d-cannot-parse-request = 要求を解釈できません
d-did-not-finish-in-time = 期限内に完了しませんでした
d-hello = こんにちは

## cueferryd/src/soloist.rs

d-not-connected-to-playback-backend-soloist = 再生バックエンド(Soloist)に接続していません
d-playback-backend-rejected-command-m = 再生バックエンドが拒否しました: { $message }
d-no-response-from-playback-backend-command = 再生バックエンドからの応答がありません(実行された可能性があります)
d-lost-connection-to-playback-backend-command = 再生バックエンドとの接続が切れました(実行された可能性があります)
d-playback-backend-is-busy-with-previous = 再生バックエンドが前の操作で混み合っています(実行していません)
d-ws-addr-is-invalid = ws.addr が不正です
d-ws-addr-is-not-loopback-address = ws.addr がループバックではありません
d-ws-port-is-invalid = ws.port が不正です
d-connection-timed-out = 接続がタイムアウトしました

## cueferryd/src/supervisor.rs

d-executable-was-not-found = 実行ファイルが見つかりません
d-cannot-run-executable-permission = 実行ファイルを実行できません(権限)
d-failed-to-start-k = 起動に失敗しました({ $k })

## cueferry/src/tui/mod.rs (language switch; shown in the new language)
tui-language-save-failed = 言語: { $name }(設定を保存できませんでした: { $e })
tui-language-env-wins = 言語: { $name }(環境変数 CUEFERRY_LANG があるため、次回の起動では CUEFERRY_LANG が優先されます)
tui-language-saved = 言語: { $name }(保存しました)

## clap --help texts (key = help-<command words>[--<arg>])

help-cueferry = Spotify の個人用 CLI(cueferryd に接続して操作する)
help-cueferry--json = 結果とエラーを JSON で標準出力に出す。
help-cueferry--format = 一覧と `now` の出力の書式(例: `%t - %a`)。`now` は %t 曲名 %a アーティスト %b アルバム %u URI %U URL %s 状態 %d 再生先 %v 音量 %e 経過 %l 長さ。一覧は %i 番号 %n 名前 %a 詳細 %u URI %U URL。`%%` は %。`--json` のときは無視する。
help-tui = 端末の UI を起動する。
help-doctor = 状態を診断する(cueferryd、ログイン、再生バックエンド、Soloist の期限)。
help-now = いま再生している曲と再生先を表示する。
help-watch = 状態の変化を流し続ける(`--json` で1行1件の JSON)。Ctrl-C で止める。
help-watch--count = この件数を出したら終了する(最初の1件は現在の状態)。
help-completions = シェルの補完スクリプトを出力する。
help-login = Spotify にログインする(ブラウザで承認)。
help-logout = ログアウトして、保存済みのトークンを消す。
help-status = ログイン状態を確認する。
help-search = 検索する。
help-search--limit = 1回の件数(最大10)。
help-search--offset = 開始位置(0〜990。Spotify は offset と limit の合計を1000までに制限する)。
help-play = 再生を始める(URI を指定すると、その曲やアルバム、プレイリストなどから)。
help-play--uri = `spotify:track|episode|album|artist|playlist|show:...`。省略すると、再開する。
help-play--name = 名前で検索して、最初の一致を再生する。
help-play--kind = `--name` の種別。
help-pause = 一時停止する。
help-next = 次の曲へ。
help-prev = 前の曲へ。
help-seek = 指定の位置(秒)へ移動する。
help-vol = 音量を設定する(0〜100)。
help-shuffle = シャッフルの切り替え。
help-repeat = リピートの設定。
help-recent = 最近再生した曲(新しい順)。
help-artist = アーティスト。
help-artist-albums = アーティストのアルバムとシングルの一覧。
help-artist-albums--artist = ID か `spotify:artist:...`。
help-album = アルバム。
help-album-tracks = アルバムの曲の一覧。
help-album-tracks--album = ID か `spotify:album:...`。
help-queue = 再生キュー。
help-queue-show = これから再生する曲の一覧を表示する。
help-queue-add = キューへ追加する(`spotify:track:...` か `spotify:episode:...`)。
help-playlist = プレイリスト。
help-playlist-list = 自分のプレイリストの一覧。
help-playlist-show = プレイリストの中身(自分が所有または共同編集するもののみ)。
help-playlist-show--playlist = ID か `spotify:playlist:...`。
help-playlist-add = 曲を追加する(1回100件まで)。
help-playlist-add--position = 追加する位置(1 始まり)。省略すると末尾。
help-playlist-remove = 曲を削除する。`--yes` が必要。
help-playlist-remove--yes = 確認済みであることを示す。
help-playlist-remove--snapshot = この版(snapshot_id)に対してだけ適用する。
help-playlist-move = 曲を移動する(位置は 1 始まりで、`to` は移動後の位置)。
help-playlist-delete = プレイリストを削除する(ライブラリから外す)。`--yes` が必要。
help-playlist-create = プレイリストを作る。`--public` か `--private` が必要。
help-library = ライブラリ(保存した曲、アルバム、フォロー中のアーティスト)。
help-library-list = 保存した曲の一覧。
help-library-albums = 保存したアルバムの一覧。
help-library-artists = フォロー中のアーティストの一覧(続きは `--after` に、表示された ID を渡す)。
help-library-artists--after = 前回の最後のアーティストの ID(`spotify:artist:...` でもよい)。
help-library-save = 曲を保存する(1回40件まで)。
help-library-remove = 保存した曲を外す。`--yes` が必要。
help-device = 再生デバイス。
help-device-list = デバイスの一覧。
help-device-use = 再生先を、名前で指定したデバイスへ切り替える。
help-recent--limit = 曲数(最大50)。
help-artist-albums--limit = 1回の件数(最大50)。
help-album-tracks--limit = 1回の件数(最大50)。
help-library-albums--limit = 1回の件数(最大50)。
help-library-artists--limit = 1回の件数(最大50)。
help-artist-albums--offset = 開始位置。
help-album-tracks--offset = 開始位置。
help-library-albums--offset = 開始位置。
help-playlist-delete--yes = 操作を確認する。
help-library-remove--yes = 操作を確認する。
