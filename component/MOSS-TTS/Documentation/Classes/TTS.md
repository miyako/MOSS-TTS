# TTS

`cs.Moss.TTS.new({target : Text})` creates the MOSS-TTS feature API.
The namespace is configured independently of the repository/component name.
Within the component, the class is `cs.TTS`.

`target` may be omitted on macOS (universal). On Windows, explicitly pass
`"Windows-x64"`. `"macOS-universal"` is also accepted on macOS. Other target
values produce `unsupported_architecture`; no processor-name heuristic is used.

| Method | Result |
| --- | --- |
| `version() : Object` | CLI version response decoded into `result.value` |
| `models(cacheFolder : Text) : Object` | Model catalog with cache state in `result.value.models` |
| `voices(cacheFolder : Text) : Object` | Built-in and enrolled voices in `result.value` |
| `doctor(cacheFolder : Text) : Object` | Runtime/model diagnostics in `result.value` |
| `synthesize(options : Object) : Object` | Synthesizes `options.text` to `options.outputFile`; response in `result.value` |

All methods are synchronous and enforce a finite process timeout: 30–60 s for
queries and `options.timeout` seconds (1–3600, default 300) for synthesis.
Success is `{ok:true, stdout:Text, stderr:Text, exitCode:0, value:Object}`;
for `version`, `value` is
`{"backend":"onnxruntime","execution_provider":"cpu","protocol":1,"version":"21.0.1"}`.
Failures have `ok:false` and `error:{code,message{,details}}`; when the CLI
writes a protocol error object to stderr, its `code`/`message`/`details` are
adopted so 4D callers can branch on stable codes such as `model_not_cached`,
`voice_not_found`, `empty_text` or `protocol_mismatch`. Prelaunch failures
have no `exitCode`.

`synthesize` options (an Object; unknown keys are ignored; 4D-side validation
returns `invalid_argument` before any process starts):

| Key | Type | Meaning |
| --- | --- | --- |
| `text` | Text (required) | Text to speak; empty/whitespace-only is rejected |
| `outputFile` | Text (required) | Destination WAV path (48 kHz stereo PCM16) |
| `voice` | Text | Built-in voice name (e.g. `Junhao`) or enrolled profile name |
| `promptAudio` | Text | Reference WAV for voice cloning (mutually exclusive with `voice`) |
| `promptText` | Text | Transcript of the reference audio |
| `language` | Text | Language hint from the CLI's verified allow-list |
| `seed` | Real | Sampling seed; omit for the model default (1234) |
| `sampleMode` | Text | `"fixed"`, `"full"` or `"greedy"` |
| `normalizeText` | Boolean | Robust text normalization (default `true`) |
| `maxNewFrames` | Integer | 1–3750 frame budget |
| `chunkTokenBudget` | Integer | 1–375 tokens per chunk |
| `threads` | Integer | ONNX Runtime thread count (0 = automatic) |
| `mono` | Boolean | Write mono WAV (default stereo) |
| `overwrite` | Boolean | Allow replacing an existing output file |
| `cacheFolder` | Text | Model cache folder (defaults to the platform cache) |
| `requestFolder` | Text | Folder for the temporary request file (defaults to the system temporary folder) |
| `timeout` | Integer | Process timeout seconds for this synthesis |

Synthesis success `value`:
`{protocol:1, request_id, status:"completed", text_chunks, frames,
audio:{file, sample_rate, channels, samples, duration_seconds}}`.

The request is written as a temporary JSON file (named
`moss-tts-request-<uuid>.json`) and deleted after the run; text, voice names
and file paths are passed as JSON data, never shell words.

Unexpected system errors are captured narrowly with diagnostic details.
The protocol version must be numeric before comparison with version 1; Boolean
and Null versions are rejected without a 4D type-comparison error. Top-level
Boolean, Null, numeric and Collection payloads are rejected before field access.

```4d
var $tool : cs.Moss.TTS
var $target : Text
$target:="macOS-universal"
If (Is Windows)
  $target:="Windows-x64"
End if
$tool:=cs.Moss.TTS.new($target)

var $result : Object
$result:=$tool.version()  // {ok:true, value:{protocol:1, version:"21.0.1", ...}}

var $options : Object
$options:=New object("text"; "Hello from 4D."; "outputFile"; "/tmp/hello.wav"; "voice"; "Junhao")
$result:=$tool.synthesize($options)
If ($result.ok)
  ALERT("Synthesized "+String($result.value.audio.duration_seconds)+" s of audio")
Else
  ALERT($result.error.code+": "+$result.error.message)
End if
```

The bundled CLI and both MOSS-TTS-Nano ONNX model halves are downloaded and
pinned by `moss-tts download-model`; synthesis without a complete cache fails
with `model_not_cached` and lists the missing files.
