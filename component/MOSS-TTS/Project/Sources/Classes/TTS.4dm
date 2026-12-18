property _cli : cs._CLI

Class constructor($target : Text)
	This._cli:=cs._CLI.new("moss-tts"; $target)

// Raw CLI responses (ok/stdout/stderr/exitCode) are decoded here into
// protocol-v1 values: `value` carries the parsed response object on success,
// `error` carries the CLI's structured error (code/message/details) on failure.
Function version()->$result : Object
	$result:=This._run(New collection("--version"); 30)

Function models($cacheFolder : Text)->$result : Object
	var $arguments : Collection
	$arguments:=New collection("models"; "--json")
	If ($cacheFolder#"")
		$arguments.push("--cache-folder"; $cacheFolder)
	End if 
	$result:=This._run($arguments; 60)

Function voices($cacheFolder : Text)->$result : Object
	var $arguments : Collection
	$arguments:=New collection("voices"; "--json")
	If ($cacheFolder#"")
		$arguments.push("--cache-folder"; $cacheFolder)
	End if 
	$result:=This._run($arguments; 60)

Function doctor($cacheFolder : Text)->$result : Object
	var $arguments : Collection
	$arguments:=New collection("doctor"; "--json")
	If ($cacheFolder#"")
		$arguments.push("--cache-folder"; $cacheFolder)
	End if 
	$result:=This._run($arguments; 120)

// $options keys (all optional unless noted):
//  text (Text, required), outputFile (Text, required),
//  voice, promptAudio, promptText, language, model, codecModel, cacheFolder,
//  requestFolder (Text, folder for the temporary request file),
//  seed (integer), sampleMode ("fixed"|"full"|"greedy"), normalizeText (Boolean),
//  maxNewFrames, chunkTokenBudget, threads (integers),
//  mono, overwrite (Boolean), timeout (integer seconds 1..3600, default 300)
Function synthesize($options : Object)->$result : Object
	var $arguments : Collection
	var $cacheFolder; $key; $language; $model; $codecModel; $payload : Text
	var $outputFile; $promptAudio; $promptText; $requestFolder; $sampleMode; $text; $voice : Text
	var $chunkTokenBudget; $maxNewFrames; $threads : Integer
	var $seed : Real
	var $normalizeText; $mono; $overwrite : Boolean
	var $timeout : Integer
	var $output; $request : Object
	var $requestFile : 4D.File
	var $previous : Text
	var CLI_LastErrors : Collection

	If ((Value type($options)#Is object) | ($options=Null))
		return New object("ok"; False; "error"; New object("code"; "invalid_argument"; "message"; "Synthesis options object is required"))
	End if

	$text:=""
	$outputFile:=""
	$voice:=""
	$promptAudio:=""
	$promptText:=""
	$language:=""
	$model:=""
	$codecModel:=""
	$cacheFolder:=""
	$requestFolder:=""
	$sampleMode:=""
	$seed:=0
	$maxNewFrames:=0
	$chunkTokenBudget:=0
	$threads:=0
	$normalizeText:=True
	$mono:=False
	$overwrite:=False
	$timeout:=300

	For each ($key; OB Keys($options))
		Case of
			: ($key="text")
				If (Value type($options.text)#Is text)
					return New object("ok"; False; "error"; New object("code"; "invalid_argument"; "message"; "options.text must be Text"; "details"; New object("field"; "text")))
				End if
				$text:=$options.text
			: ($key="outputFile")
				If (Value type($options.outputFile)#Is text)
					return New object("ok"; False; "error"; New object("code"; "invalid_argument"; "message"; "options.outputFile must be Text"; "details"; New object("field"; "outputFile")))
				End if
				$outputFile:=$options.outputFile
			: ($key="voice")
				If (Value type($options.voice)=Is text)
					$voice:=$options.voice
				End if
			: ($key="promptAudio")
				If (Value type($options.promptAudio)=Is text)
					$promptAudio:=$options.promptAudio
				End if
			: ($key="promptText")
				If (Value type($options.promptText)=Is text)
					$promptText:=$options.promptText
				End if
			: ($key="language")
				If (Value type($options.language)=Is text)
					$language:=$options.language
				End if
			: ($key="model")
				If (Value type($options.model)=Is text)
					$model:=$options.model
				End if
			: ($key="codecModel")
				If (Value type($options.codecModel)=Is text)
					$codecModel:=$options.codecModel
				End if
			: ($key="cacheFolder")
				If (Value type($options.cacheFolder)=Is text)
					$cacheFolder:=$options.cacheFolder
				End if
			: ($key="requestFolder")
				If (Value type($options.requestFolder)=Is text)
					$requestFolder:=$options.requestFolder
				End if
			: ($key="sampleMode")
				If (Value type($options.sampleMode)=Is text)
					$sampleMode:=$options.sampleMode
				End if
			: ($key="seed")
				If (Value type($options.seed)=Is real)
					$seed:=$options.seed
				End if
			: ($key="maxNewFrames")
				If (Value type($options.maxNewFrames)=Is real)
					$maxNewFrames:=$options.maxNewFrames
				End if
			: ($key="chunkTokenBudget")
				If (Value type($options.chunkTokenBudget)=Is real)
					$chunkTokenBudget:=$options.chunkTokenBudget
				End if
			: ($key="threads")
				If (Value type($options.threads)=Is real)
					$threads:=$options.threads
				End if
			: ($key="normalizeText")
				If (Value type($options.normalizeText)=Is boolean)
					$normalizeText:=$options.normalizeText
				End if
			: ($key="mono")
				If (Value type($options.mono)=Is boolean)
					$mono:=$options.mono
				End if
			: ($key="overwrite")
				If (Value type($options.overwrite)=Is boolean)
					$overwrite:=$options.overwrite
				End if
			: ($key="timeout")
				If (Value type($options.timeout)=Is real)
					$timeout:=$options.timeout
				End if
		End case
	End for each


	If ($text="")
		return New object("ok"; False; "error"; New object("code"; "invalid_argument"; "message"; "options.text is required"; "details"; New object("field"; "text")))
	End if
	If ($outputFile="")
		return New object("ok"; False; "error"; New object("code"; "invalid_argument"; "message"; "options.outputFile is required"; "details"; New object("field"; "outputFile")))
	End if

	$request:=New object("protocol"; 1; "operation"; "synthesize"; "text"; $text; "rate"; 1.0; "normalize_text"; $normalizeText)
	$output:=New object("mode"; "file"; "file"; $outputFile; "mono"; $mono; "overwrite"; $overwrite)
	$request.output:=$output
	If ($voice#"")
		$request.voice:=$voice
	End if
	If ($promptAudio#"")
		$request.prompt_audio:=$promptAudio
	End if
	If ($promptText#"")
		$request.prompt_text:=$promptText
	End if
	If ($language#"")
		$request.language:=$language
	End if
	If ($model#"")
		$request.model:=$model
	End if
	If ($codecModel#"")
		$request.codec_model:=$codecModel
	End if
	If ($sampleMode#"")
		$request.sample_mode:=$sampleMode
	End if
	If ($seed#0)
		$request.seed:=$seed
	End if
	If ($maxNewFrames>0)
		$request.max_new_frames:=$maxNewFrames
	End if
	If ($chunkTokenBudget>0)
		$request.chunk_token_budget:=$chunkTokenBudget
	End if
	If ($threads>0)
		$request.threads:=$threads
	End if

	If ($requestFolder="")
		If (Is Windows)
			$requestFolder:=Temporary folder
		Else
			// Temporary folder returns an HFS path on macOS.
			$requestFolder:=Convert path system to POSIX(Temporary folder)
		End if
	End if
	If ($requestFolder#"")
		Case of
			: (Substring($requestFolder; Length($requestFolder); 1)="/")
			: (Substring($requestFolder; Length($requestFolder); 1)=Char(92))
			: (Is Windows)
				$requestFolder:=$requestFolder+Char(92)
			Else
				$requestFolder:=$requestFolder+"/"
		End case
	End if
	$requestFile:=This._requestFile($requestFolder)
	If ($requestFile=Null)
		return New object("ok"; False; "error"; New object("code"; "internal_error"; "message"; "Could not create the temporary synthesis request"))
	End if

	$result:=New object("ok"; False; "error"; New object("code"; "internal_error"; "message"; "Synthesis request could not be written"))
	$previous:=Method called on error(ek local)
	CLI_LastErrors:=Null
	ON ERR CALL("_CaptureError"; ek local)
	$requestFile.setText(JSON Stringify($request))
	If (CLI_LastErrors=Null)
		$arguments:=New collection("synthesize"; "--request"; $requestFile)
		If ($cacheFolder#"")
			$arguments.push("--cache-folder"; $cacheFolder)
		End if
		$result:=This._run($arguments; $timeout)
	End if
	ON ERR CALL("_CaptureError"; ek local)
	$requestFile.delete()
	ON ERR CALL($previous; ek local)
	CLI_LastErrors:=Null
	return $result

Function _requestFile($folderPath : Text)->$file : 4D.File
	var $previous : Text
	var CLI_LastErrors : Collection
	$previous:=Method called on error(ek local)
	CLI_LastErrors:=Null
	ON ERR CALL("_CaptureError"; ek local)
	If (Is Windows)
		$file:=File($folderPath+"moss-tts-request-"+Generate UUID+".json"; fk platform path)
	Else
		$file:=File($folderPath+"moss-tts-request-"+Generate UUID+".json"; fk posix path)
	End if
	ON ERR CALL($previous; ek local)
	If (CLI_LastErrors#Null)
		$file:=Null
	End if
	CLI_LastErrors:=Null

// Executes a CLI command list and decodes the protocol response. A nonzero
// exit status keeps the available stdout/stderr and adopts the CLI's parsed
// error object when stderr carries one.
Function _run($arguments : Collection; $timeout : Integer)->$result : Object
	var $code; $message; $stderr : Text
	var $decoded : Object
	$result:=This._cli.execute($arguments; $timeout)
	If (Not($result.ok))
		$stderr:=""
		If (Value type($result.stderr)=Is text)
			$stderr:=$result.stderr
		End if
		$decoded:=This._parseJson($stderr)
		If (($decoded#Null) & (Value type($decoded)=Is object))
			If (Value type($decoded.error)=Is object)
				$code:=""
				$message:=""
				If (Value type($decoded.error.code)=Is text)
					$code:=$decoded.error.code
				End if
				If (Value type($decoded.error.message)=Is text)
					$message:=$decoded.error.message
				End if
				If (($code#"") | ($message#""))
					$result.error:=New object("code"; $code; "message"; $message; "stderr"; $stderr)
					If (Value type($decoded.error.details)=Is object)
						$result.error.details:=$decoded.error.details
					End if
				End if
			End if
		End if
		return $result
	End if
	$decoded:=This._decode($result)
	return $decoded

// JSON Parse of arbitrary CLI output with a local error handler.
Function _parseJson($text : Text)->$parsed : Variant
	var $previous : Text
	var CLI_LastErrors : Collection
	$previous:=Method called on error(ek local)
	CLI_LastErrors:=Null
	ON ERR CALL("_CaptureError"; ek local)
	$parsed:=JSON Parse($text)
	ON ERR CALL($previous; ek local)
	If (CLI_LastErrors#Null)
		$parsed:=Null
	End if
	CLI_LastErrors:=Null

// Decodes a successful CLI stdout into the protocol-v1 response object.
// The protocol guard runs in separate If statements: 4D Boolean expressions
// do not safely short-circuit type-sensitive operations.
Function _decode($result : Object)->$decoded : Object
	var $payload : Variant
	var $previous : Text
	var $parseErrors : Collection
	var CLI_LastErrors : Collection
	If (Not($result.ok))
		return $result
	End if
	$previous:=Method called on error(ek local)
	CLI_LastErrors:=Null
	ON ERR CALL("_CaptureError"; ek local)
	$payload:=JSON Parse($result.stdout)
	ON ERR CALL($previous; ek local)
	$parseErrors:=CLI_LastErrors
	CLI_LastErrors:=Null
	If (($parseErrors#Null) | (Value type($payload)#Is object))
		$result.ok:=False
		$result.error:=New object("code"; "invalid_protocol"; "message"; "CLI response must be a JSON object"; "details"; $parseErrors)
		return $result
	End if
	If (Value type($payload.protocol)#Is real)
		$result.ok:=False
		$result.error:=New object("code"; "invalid_protocol"; "message"; "Unsupported CLI protocol version")
		return $result
	End if
	If ($payload.protocol#1)
		$result.ok:=False
		$result.error:=New object("code"; "invalid_protocol"; "message"; "Unsupported CLI protocol version")
		return $result
	End if
	$result.value:=$payload
	$decoded:=$result
