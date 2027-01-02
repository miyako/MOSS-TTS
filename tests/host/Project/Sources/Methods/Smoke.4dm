//%attributes = {"invisible":true}
var $ignored : Integer
var $parameter; $name; $target : Text
var $cacheFolder; $expectedCache; $folderPath : Text
var $options; $request; $result; $report : Object
var $tool : cs.Moss.TTS
var $requestFile; $statusFile : 4D.File
var $renamedExecutable : 4D.File
var $cases : Collection
var $invalid : Variant
var HOST_StatusFile : 4D.File
var HOST_Phase : Text
var HOST_PreviousHandler : Text
$ignored:=Get database parameter(User param value; $parameter)
If (Is Windows)
	$requestFile:=File($parameter; fk platform path)
Else
	$requestFile:=File($parameter; fk posix path)
End if
$request:=JSON Parse($requestFile.getText())
If (Is Windows)
	$statusFile:=File($request.status; fk platform path)
Else
	$statusFile:=File($request.status; fk posix path)
End if
$statusFile.setText("{\"success\":false,\"phase\":\"starting\"}")
HOST_StatusFile:=$statusFile
HOST_Phase:="constructor"
HOST_PreviousHandler:=Method called on error(ek local)
ON ERR CALL("Host_error"; ek local)
$target:="macOS-universal"
If (Is Windows)
	$target:="Windows-x64"
End if
$tool:=cs.Moss.TTS.new($target)
$report:=New object("success"; True; "finished"; False; "cases"; New collection)
$report.compiled:=$tool._cli.compiled
HOST_Phase:="renamed executable"
If (Is Windows)
	$renamedExecutable:=File($request.executable; fk platform path)
Else
	$renamedExecutable:=File($request.executable; fk posix path)
End if
$report.renamedExecutable:=cs.Moss._Process.new().execute($renamedExecutable; New collection("--version"))
If (Not($report.renamedExecutable.ok))
	$report.success:=False
End if
HOST_Phase:="feature cases"
If ($request.expectCompiled#$report.compiled)
	$report.success:=False
End if
// A nonexistent cache folder reports every file as missing, deterministically.
$cacheFolder:=$requestFile.parent.path+"empty model cache/"
If (Is Windows)
	$cacheFolder:=$requestFile.parent.platformPath+"empty model cache\\"
End if
$result:=$tool.version()
$report.version:=$result
$report.cases.push($result)
If (Not($result.ok))
	$report.success:=False
Else
	If ($result.value.version#"21.0.2")
		$report.success:=False
	End if
End if
$result:=$tool.models($cacheFolder)
If (Not($result.ok))
	$report.success:=False
Else
	If ($result.value.models.length#2)
		$report.success:=False
	End if
End if
$report.models:=$result
HOST_Phase:="model errors"
$result:=$tool.voices($cacheFolder)
$report.voices:=$result
If ($result.ok | ($result.exitCode#1))
	$report.success:=False
Else
	If ($result.error.code#"model_load_failed")
		$report.success:=False
	End if
End if
HOST_Phase:="synthesis validation"
$options:=New object
$result:=$tool.synthesize($options)
$report.synthNoText:=$result
If ($result.ok | ($result.error.code#"invalid_argument"))
	$report.success:=False
End if
$options:=New object("text"; "Hello from 4D.")
$result:=$tool.synthesize($options)
$report.synthNoOutputFile:=$result
If ($result.ok | ($result.error.code#"invalid_argument"))
	$report.success:=False
End if
$invalid:=Null
$result:=$tool.synthesize($invalid)
$report.synthNotObject:=$result
If ($result.ok | ($result.error.code#"invalid_argument"))
	$report.success:=False
End if
$options:=New object("text"; 123; "outputFile"; "speech.wav")
$result:=$tool.synthesize($options)
$report.synthTextType:=$result
If ($result.ok | ($result.error.code#"invalid_argument"))
	$report.success:=False
End if
// With an empty model cache the CLI reports model_not_cached (exit 2).
$options:=New object("text"; "Hello from 4D."; "outputFile"; "speech.wav"; "cacheFolder"; $cacheFolder)
If (Is Windows)
	$options.requestFolder:=$requestFile.parent.platformPath
End if
$result:=$tool.synthesize($options)
$report.synthNotCached:=$result
If ($result.ok | ($result.exitCode#2))
	$report.success:=False
Else
	If ($result.error.code#"model_not_cached")
		$report.success:=False
	End if
End if
$report.requestFolder:=$options.requestFolder
HOST_Phase:="missing executable"
$result:=cs.Moss._CLI.new("missing-cli"; $target).execute(New collection("--version"))
$report.missing:=$result
If ($result.error.code#"missing_executable")
	$report.success:=False
End if
$result:=cs.Moss.TTS.new("unsupported-arm-target").version()
$report.unsupported:=$result
If ($result.error.code#"unsupported_architecture")
	$report.success:=False
End if
HOST_Phase:="launch failure"
$result:=cs.Moss._Process.new().execute($requestFile; New collection)
$report.launch:=$result
If ($result.error.code#"launch_failed")
	$report.success:=False
End if
HOST_Phase:="malformed protocol"
$result:=$tool._decode(New object("ok"; True; "stdout"; "not json"; "stderr"; ""; "exitCode"; 0))
$report.protocol:=$result
If ($result.error.code#"invalid_protocol")
	$report.success:=False
End if
$report.protocolTypes:=New collection
For each ($name; New collection("{\"protocol\":true,\"version\":\"invalid\"}"; "{\"protocol\":false,\"version\":\"invalid\"}"))
	$result:=$tool._decode(New object("ok"; True; "stdout"; $name; "stderr"; ""; "exitCode"; 0))
	$report.protocolTypes.push($result)
	If ($result.ok | ($result.error.code#"invalid_protocol"))
		$report.success:=False
	End if
End for each
$report.protocolScalars:=New collection
For each ($name; New collection("true"; "false"; "null"; "1"; "[]"))
	$result:=$tool._decode(New object("ok"; True; "stdout"; $name; "stderr"; ""; "exitCode"; 0))
	$report.protocolScalars.push($result)
	If ($result.ok | ($result.error.code#"invalid_protocol"))
		$report.success:=False
	End if
End for each
HOST_Phase:="File argument"
$result:=cs.Moss._CLI.new("moss-tts"; $target).execute(New collection("models"; "--json"; "--cache-folder"; $requestFile))
$report.fileArgument:=$result
If (Not($result.ok))
	$report.success:=False
Else
	$report.fileArgumentPath:=JSON Parse($result.stdout).models[0].cache_folder
	$folderPath:=$requestFile.path
	If (Is Windows)
		$folderPath:=$requestFile.platformPath
	End if
	If ($report.fileArgumentPath#$folderPath)
		$report.success:=False
	End if
End if
HOST_Phase:="Folder argument"
$result:=cs.Moss._CLI.new("moss-tts"; $target).execute(New collection("models"; "--json"; "--cache-folder"; $requestFile.parent))
$report.folderArgument:=$result
If (Not($result.ok))
	$report.success:=False
Else
	$report.folderArgumentPath:=JSON Parse($result.stdout).models[0].cache_folder
	$folderPath:=$requestFile.parent.path
	If (Is Windows)
		$folderPath:=$requestFile.parent.platformPath
	End if
	If ($report.folderArgumentPath#$folderPath)
		$report.success:=False
	End if
End if
$report.rejectedArguments:=New collection
HOST_Phase:="scalar arguments"
For each ($invalid; New collection(123; 1.25; True; False; Null; Current date; Current time; New collection; New object))
	$result:=cs.Moss._Process.new().execute($requestFile; New collection($invalid))
	$report.rejectedArguments.push(New object("type"; Value type($invalid); "result"; $result))
	If ($result.ok | ($result.error.code#"invalid_argument"))
		$report.success:=False
	End if
End for each
$report.rejectedNul:=New collection
HOST_Phase:="NUL arguments"
For each ($name; New collection(Char(0)+"prefix"; "middle"+Char(0)+"suffix"; "trailing"+Char(0)))
	$result:=cs.Moss._Process.new().execute($requestFile; New collection($name))
	$report.rejectedNul.push($result)
	If ($result.ok | ($result.error.code#"invalid_argument"))
		$report.success:=False
	End if
End for each
$report.missingFile:=cs.Moss._Process.new().execute(Null; New collection)
$report.missingArguments:=cs.Moss._Process.new().execute($requestFile; Null)
If ($report.missingFile.ok | ($report.missingFile.error.code#"invalid_argument"))
	$report.success:=False
End if
If ($report.missingArguments.ok | ($report.missingArguments.error.code#"invalid_argument"))
	$report.success:=False
End if
$report.finished:=True
ON ERR CALL(HOST_PreviousHandler; ek local)
$statusFile.setText(JSON Stringify($report))
HOST_StatusFile:=Null
HOST_Phase:=""
HOST_PreviousHandler:=""
QUIT 4D
