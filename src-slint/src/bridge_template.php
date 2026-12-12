<?php
$_rbw_eh = '{{RBW_EXPECTED_HASH}}';
$_rbw_tk = '';
if (!empty($_SERVER['HTTP_X_RBW_TOKEN'])) {
    $_rbw_tk = (string)$_SERVER['HTTP_X_RBW_TOKEN'];
} elseif (!empty($_SERVER['REDIRECT_HTTP_X_RBW_TOKEN'])) {
    $_rbw_tk = (string)$_SERVER['REDIRECT_HTTP_X_RBW_TOKEN'];
} elseif (function_exists('getallheaders')) {
    foreach ((array)getallheaders() as $_k => $_v) {
        if (strcasecmp((string)$_k, 'X-RBW-Token') === 0) {
            $_rbw_tk = (string)$_v;
            break;
        }
    }
} elseif (function_exists('apache_request_headers')) {
    foreach ((array)apache_request_headers() as $_k => $_v) {
        if (strcasecmp((string)$_k, 'X-RBW-Token') === 0) {
            $_rbw_tk = (string)$_v;
            break;
        }
    }
}
if ($_rbw_tk === '' && isset($_POST['_rbw_tk']) && is_string($_POST['_rbw_tk'])) {
    $_rbw_tk = $_POST['_rbw_tk'];
}
if (strlen($_rbw_eh) !== 64 || $_rbw_tk === '' || !hash_equals($_rbw_eh, hash('sha256', (string)$_rbw_tk))) {
    http_response_code(404);
    exit;
}
$_rbw_rk = hash('sha256', $_rbw_tk . '|rbw_k', true);
function _r0($h) {
    global $_rbw_rk;
    $b = hex2bin($h);
    if ($b === false || strlen($b) < 2) return '';
    $s = substr($b, 0, 2);
    $c = substr($b, 2);
    $n = strlen($c);
    if ($n === 0) return '';
    $k = hash('sha256', $_rbw_rk . $s, true);
    if ($n > 32) $k = str_repeat($k, (int)ceil($n / 32));
    return $c ^ substr($k, 0, $n);
}
/*__RBW_OBF_START__*/
date_default_timezone_set('Asia/Ho_Chi_Minh');
error_reporting(E_ALL & ~E_DEPRECATED & ~E_USER_DEPRECATED & ~E_NOTICE);
ini_set('display_errors', 0);
@set_time_limit(600);
@ini_set('max_execution_time', 600);

register_shutdown_function(function () {
    $error = error_get_last();
    if ($error && ($error['type'] === E_ERROR || $error['type'] === E_PARSE || $error['type'] === E_COMPILE_ERROR)) {
        if (ob_get_level() > 0) @ob_clean();
        echo json_encode(['status' => 'error', 'message' => 'PHP Fatal Error: ' . $error['message'], 'file' => $error['file'], 'line' => $error['line']]);
        exit;
    }
});

/**
 * RamboWoon Deployment Bridge [v6.4 Secure Bridge]
 * Precision Deployment & Atomic Security
 */
class RamboWoonBridge
{
    private $version;
    private $action;
    private $authToken;

    public function __construct($authToken = '')
    {
        $this->version = '6.4 Secure Bridge';
        $this->action = $_GET['action'] ?? '';
        $this->authToken = $authToken;
    }

    public function run()
    {
        switch ($this->action) {
            case 'ping':
                $this->ping();
                break;
            case 'clearImages':
                $this->clearImages();
                break;
            case 'deploy':
                $this->deploy();
                break;
            case 'deployDb':
                $this->deployDb();
                break;
            case 'checkDb':
                $this->checkDb();
                break;
            case 'cleanup':
                $this->cleanup();
                break;
            case 'package':
                $this->package();
                break;
            case 'scanFiles':
                $this->scanFiles();
                break;
            case 'cloudDeploy':
                $this->cloudDeploy();
                break;
            case 'downloadTemp':
                $this->downloadTemp();
                break;
            case 'cleanupTemp':
                $this->cleanupTemp();
                break;
            case 'getDbSchema':
                $this->getDbSchema();
                break;
            case 'syncDbSchema':
                $this->syncDbSchema();
                break;
            case 'clearCompiled':
            case 'clearCache':
                $this->clearCompiled();
                break;
            case 'extractZip':
                $this->extractZip();
                break;
            case 'deleteItems':
                $this->deleteItems();
                break;
            case 'zipItems':
                $this->zipItems();
                break;
            default:
                echo json_encode(['status' => 'error', 'message' => 'Invalid action']);
                break;
        }
    }

    private function ping()
    {
        header('Content-Type: application/json');
        die(json_encode(['status' => 'success', 'message' => 'pong', 'version' => $this->version, 'php' => PHP_VERSION]));
    }

    public function deploy($previousResults = [])
    {
        $results = is_array($previousResults) ? $previousResults : [];
        $zipFile = 'dist.zip';
        $sqlFile = 'dist.sql';

        $baseDir = __DIR__;
        $results[] = "Bridge Work Dir: " . $baseDir;

        // Multi-level file resolution (current, parent, grandparent)
        $searchPaths = ['.', '..', '../..'];
        foreach ($searchPaths as $path) {
            if (!file_exists($sqlFile) && file_exists($path . '/dist.sql')) {
                $sqlFile = $path . '/dist.sql';
                $results[] = "SQL found in: $sqlFile";
            }
            if (!file_exists($zipFile) && file_exists($path . '/dist.zip')) {
                $zipFile = $path . '/dist.zip';
                $results[] = "ZIP found in: $zipFile";
            }
        }

        $isSqlSuccess = false;
        $isZipSuccess = false;

        // Robust data parsing (v6.3 Ultra Recov)
        $dbRaw = $_POST['db_config'] ?? null;
        $appRaw = $_POST['app_config'] ?? null;

        if (!$dbRaw) {
            $rawInput = file_get_contents('php://input');
            if (!empty($rawInput)) {
                parse_str($rawInput, $inputData);
                $dbRaw = $inputData['db_config'] ?? null;
                $appRaw = $inputData['app_config'] ?? null;
            }
        }

        $dbConfig = json_decode($dbRaw, true);
        $appConfig = json_decode($appRaw, true);

        // Download package if URLs are provided (Cloud Transfer mode)
        if (!empty($appConfig['zip_url'])) {
            $results[] = "Downloading ZIP from Demo: " . $appConfig['zip_url'];
            if ($this->downloadFile($appConfig['zip_url'], 'dist.zip')) {
                $results[] = "ZIP download SUCCESS (" . filesize('dist.zip') . " bytes)";
            } else {
                die(json_encode(['status' => 'error', 'message' => 'Lỗi: Không thể tải dist.zip từ Demo server.', 'logs' => $results]));
            }
        }
        if (!empty($appConfig['sql_url'])) {
            $results[] = "Downloading SQL from Demo: " . $appConfig['sql_url'];
            if ($this->downloadFile($appConfig['sql_url'], 'dist.sql')) {
                $results[] = "SQL download SUCCESS (" . filesize('dist.sql') . " bytes)";
            } else {
                die(json_encode(['status' => 'error', 'message' => 'Lỗi: Không thể tải dist.sql từ Demo server.', 'logs' => $results]));
            }
        }

        if (empty($dbConfig) || empty($dbConfig['name'])) {
            $dbConfig = $this->getDbConfig();
            $results[] = "Loaded database config from server (Host=" . ($dbConfig['host'] ?? 'localhost') . ", DB=" . ($dbConfig['name'] ?? 'none') . ")";
        }

        $results = array_merge($results, $previousResults);
        $results[] = "--- Starting Deploy [Bridge {$this->version}] ---";

        // Backup existing .htaccess if skip runs
        $htaccessBackup = null;
        if (!empty($_POST['skip_htaccess']) && file_exists('.htaccess')) {
            $htaccessBackup = file_get_contents('.htaccess');
            $results[] = "Backed up local .htaccess";
        }

        // Backup existing .env to preserve server-side settings
        $envBackup = null;
        if (file_exists('.env')) {
            $envBackup = file_get_contents('.env');
            $results[] = "Backed up existing .env configuration";
        }

        // Backup existing libraries/config.php to preserve server-side settings
        $configPhpBackup = null;
        if (file_exists('libraries/config.php')) {
            $configPhpBackup = file_get_contents('libraries/config.php');
            $results[] = "Backed up existing libraries/config.php configuration";
        }

        // Clean up any old files with backslashes in their names from previous buggy deploys
        try {
            if (class_exists('DirectoryIterator')) {
                $dir = new DirectoryIterator($baseDir);
                foreach ($dir as $fileinfo) {
                    if (!$fileinfo->isDot() && !$fileinfo->isDir()) {
                        $filename = $fileinfo->getFilename();
                        if (strpos($filename, '\\') !== false) {
                            @unlink($baseDir . '/' . $filename);
                        }
                    }
                }
            }
        } catch (\Exception $e) {
            // Ignore
        }

        // 1. Unzip - Use System Unzip if possible (Fast & avoids 500)
        if (file_exists($zipFile)) {
            $results[] = "Extracting package (" . filesize($zipFile) . " bytes)...";
            $unzipped = false;

            // Read zip metadata for progress reporting
            $totalFiles = 0;
            $uncompressedSize = 0;
            if (class_exists('ZipArchive')) {
                $zipMeta = new ZipArchive();
                if ($zipMeta->open($zipFile) === TRUE) {
                    $totalFiles = $zipMeta->numFiles;
                    for ($i = 0; $i < $totalFiles; $i++) {
                        $stat = $zipMeta->statIndex($i);
                        $uncompressedSize += $stat['size'];
                    }
                    $zipMeta->close();
                }
            }

            // Method 1: System Unzip (Fastest)
            $unzipped = false;
            if (function_exists('exec')) {
                @exec("unzip -o $zipFile -d .", $output, $returnVar);
                if (isset($returnVar) && $returnVar === 0) {
                    $unzipped = true;
                    $extractedFiles = is_array($output) ? count($output) : $totalFiles;
                    $results[] = "Package extracted via system unzip: $extractedFiles entries. Total size: " . round($uncompressedSize / 1024 / 1024, 2) . " MB";
                }
            }

            if (!$unzipped) {
                // Method 2: PHP Fallback
                if (class_exists('ZipArchive')) {
                    $zip = new ZipArchive();
                    if ($zip->open($zipFile) === TRUE) {
                        if ($zip->extractTo('.')) {
                            $unzipped = true;
                            $results[] = "Package extracted via PHP ZipArchive: $totalFiles files. Total size: " . round($uncompressedSize / 1024 / 1024, 2) . " MB";
                        }
                        $zip->close();
                    }
                }
            }

            if ($unzipped) {
                $isZipSuccess = true;

                // Clear Laravel bootstrap config/routes cache if present
                $cacheFiles = [
                    'bootstrap/cache/config.php',
                    'bootstrap/cache/routes.php',
                    'bootstrap/cache/events.php'
                ];
                foreach ($cacheFiles as $cf) {
                    if (file_exists($cf)) {
                        @unlink($cf);
                        $results[] = "Cleared Laravel cache file: $cf";
                    }
                }
            } else {
                die(json_encode(['status' => 'error', 'message' => 'Lỗi: Không thể giải nén bộ cài (Cả unzip và ZipArchive đều thất bại hoặc treo).', 'logs' => $results]));
            }
        } else {
            $results[] = "ZIP package NOT found on server";
        }

        // Restore .env after unzip (so we don't lose server-specific keys)
        if ($envBackup !== null) {
            file_put_contents('.env', $envBackup);
            $results[] = "Restored existing .env configuration";
        }

        // Restore libraries/config.php after unzip
        if ($configPhpBackup !== null) {
            file_put_contents('libraries/config.php', $configPhpBackup);
            $results[] = "Restored existing libraries/config.php configuration";
        }

        // Restore existing .htaccess
        if ($htaccessBackup !== null) {
            file_put_contents('.htaccess', $htaccessBackup);
            $results[] = "Restored local .htaccess";
        } else if (!empty($_POST['skip_htaccess']) && file_exists('.htaccess')) {
            // Unzipped Demo's htaccess on a fresh Prod instance. Strip Demo's SSL block to prevent redirect loops.
            $content = file_get_contents('.htaccess');
            $content = preg_replace('/# BEGIN RamboWoon SSL.*?# END RamboWoon SSL\s*/is', '', $content);
            file_put_contents('.htaccess', trim($content) . "\n");
        }

        // 2. Configure .env and/or libraries/config.php and .htaccess
        if (!empty($dbConfig)) {
            if (file_exists('.env') || !file_exists('libraries/config.php')) {
                $this->updateEnv($dbConfig, $appConfig);
                $results[] = "Env configured";
            }
            if (file_exists('libraries/config.php')) {
                $this->updateConfigPhp($dbConfig, $appConfig);
                $results[] = "libraries/config.php configured (debug-developer => false)";
            }
        }

        if (empty($_POST['skip_htaccess'])) {
            $this->updateHtaccess($appConfig);
            $results[] = "Htaccess configured (SSL: " . (!empty($appConfig['ssl']) ? 'On' : 'Off') . ")";
        }

        $clearDb = isset($_POST['clear_db']) ? (int)$_POST['clear_db'] : 0;

        // 3. Import SQL
        if (file_exists($sqlFile)) {
            $sqlSize = filesize($sqlFile);
            $results[] = "Found SQL file: $sqlFile ($sqlSize bytes)";
            if ($sqlSize > 0) {
                try {
                    // Wait 2 seconds for DB permissions to propagate (DirectAdmin API delay)
                    sleep(2);

                    $host = $dbConfig['host'] ?? 'localhost';
                    $dbname = $dbConfig['name'] ?? '';
                    $user = $dbConfig['user'] ?? '';
                    $pass = $dbConfig['pass'] ?? '';

                    if ($clearDb) {
                        $results[] = "Clearing database tables first...";
                        $this->clearDatabase($dbConfig);
                    }

                    // Prepend lock timeout & disable foreign keys, and perform domain replacement
                    // Ensure target database default charset is utf8mb4 BEFORE creating/importing tables
                    try {
                        $pdoInit = $this->getPdoConnection($dbConfig);
                        $pdoInit->exec("ALTER DATABASE `{$dbname}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
                    } catch (\Exception $e) {}

                    // Prepend utf8mb4, lock timeout & disable foreign keys, and perform domain replacement
                    $sqlContent = file_exists($sqlFile) ? file_get_contents($sqlFile) : '';
                    $prefixSql = "SET SESSION lock_wait_timeout = 5;\nSET FOREIGN_KEY_CHECKS = 0;\n";
                    $prefixSql = "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';\nSET CHARACTER SET utf8mb4;\nSET SESSION lock_wait_timeout = 5;\nSET FOREIGN_KEY_CHECKS = 0;\n";

                    if (!empty($appConfig['demo_domain']) && !empty($appConfig['prod_domain'])) {
                        $demoDom = trim($appConfig['demo_domain'], '/');
                        $prodDom = trim($appConfig['prod_domain'], '/');
                        if ($demoDom !== $prodDom) {
                            $sqlContent = str_ireplace($demoDom, $prodDom, $sqlContent);
                            $results[] = "Domain mapping applied to SQL: $demoDom -> $prodDom";
                        }
                    }
                    file_put_contents($sqlFile, $prefixSql . $sqlContent);

                    $hasExec = function_exists('exec');

                    // TRY METHOD 1: System MySQL Command (Better integrity)
                    if (function_exists('exec')) {
                        $outM = $resM = null;
                        @exec('mysql --version 2>&1', $outM, $resM);
                        if ($resM === 0) {
                            $passPart = !empty($pass) ? "-p'" . str_replace("'", "'\\''", $pass) . "'" : "";
                            $cmd = "mysql --host={$host} --user={$user} {$passPart} --default-character-set=utf8mb4 {$dbname} < \"{$sqlFile}\" 2>&1";
                            @exec($cmd, $importOut, $importRes);
                            if ($importRes === 0) {
                                $results[] = "Database imported via system command (mysql CLI)";
                                $isSqlSuccess = true;
                            } else {
                                $results[] = "System mysql import FAILED, falling back to PDO...";
                            }
                        }
                    }

                    if (!$isSqlSuccess) {
                        // METHOD 2: PDO Fallback (Stream import to prevent memory and timeout issues)
                        $pdo = $this->getPdoConnection($dbConfig);
                        $pdo->exec("SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';");
                        $pdo->exec("SET CHARACTER SET utf8mb4;");
                        if ($this->importSqlFileViaPdo($pdo, $sqlFile)) {
                            $results[] = "Database imported successfully via streaming PDO ($sqlSize bytes)";
                            $isSqlSuccess = true;
                        } else {
                            throw new \Exception("Streaming PDO SQL import failed");
                        }
                    }

                    // 4. Update Setting Table (Email config)
                    if ($isSqlSuccess && !empty($appConfig['email_host'])) {
                        $pdo = $this->getPdoConnection($dbConfig);
                        $this->updateSettingTable($pdo, $appConfig);
                    }
                    if ($isSqlSuccess) {
                        try {
                            $pdo = $this->getPdoConnection($dbConfig);
                            $this->normalizeDatabaseCollation($pdo);
                            $results[] = "Normalized database collation to utf8mb4_unicode_ci";
                        } catch (\Exception $e) {
                            $results[] = "Failed to normalize collation: " . $e->getMessage();
                        }
                    }
                    $results[] = "Database Import SUCCESS.";
                } catch (\Exception $e) {
                    $results[] = "DB Error: " . $e->getMessage();
                    $isAccessDenied = (stripos($e->getMessage(), 'Access denied') !== false || stripos($e->getMessage(), '1045') !== false);
                    if ($isAccessDenied) {
                        die(json_encode(['status' => 'error', 'message' => 'DB_CONNECTION_FAIL: ' . $e->getMessage(), 'logs' => $results]));
                    }
                }
            } else {
                $results[] = "DB Import: $sqlFile is empty (0 bytes)";
            }
        } else {
            $results[] = "DB Import: $sqlFile NOT found on server";
            // Debug: List files in current dir
            $dirFiles = scandir('.');
            $results[] = "Current Dir Files: " . implode(', ', $dirFiles);
        }

        if ($isZipSuccess) @unlink($zipFile);
        if ($isSqlSuccess) @unlink($sqlFile);

        // 5. CONFIGURE HTACCESS (SSL & LOCK)
        $htaccess = '.htaccess';
        $skipLock = !empty($appConfig['skip_lock']);

        if (file_exists($htaccess)) {
            $content = file_get_contents($htaccess);

            // SSL Rules
            if (!empty($appConfig['ssl']) && strpos($content, 'HTTPS') === false) {
                $sslRules = "\nRewriteEngine On\nRewriteCond %{HTTPS} off\nRewriteRule ^(.*)$ https://%{HTTP_HOST}%{REQUEST_URI} [L,R=301]\n";
                $content = $sslRules . $content;
            }

            // Lock Rules (Skip if requested)
            if ($skipLock) {
                $results[] = "Htaccess: Skip lock (Demo mode).";
            } else if (strpos($content, 'lock.php') === false) {
                if (strpos($content, 'DirectoryIndex') !== false) {
                    $content = preg_replace('/DirectoryIndex\s+/i', 'DirectoryIndex lock.php ', $content);
                } else {
                    $content = "DirectoryIndex lock.php index.php\n" . $content;
                }
                $results[] = "Website LOCKED: lock.php is active.";
            } else {
                $results[] = "Website status: Already locked.";
            }
            file_put_contents($htaccess, $content);
        } else {
            if ($skipLock) {
                $results[] = "Htaccess: Not created (Skip lock).";
            } else {
                file_put_contents($htaccess, "DirectoryIndex lock.php index.php\n");
                $results[] = "Created .htaccess with lock.php active.";
            }
        }

        // 6. Final Cleanup: Remove unwanted hosting folders (e.g. cgi-bin)
        if (is_dir('cgi-bin')) {
            $this->removeRecursive('cgi-bin');
            $results[] = "Cleanup: Removed 'cgi-bin' folder.";
        }

        // 7. DONE
        echo json_encode(['status' => 'success', 'logs' => $results]);
    }

    private function getDbConfig()
    {
        $candidates = [];
        $envDb = $this->getDbConfigFromEnv();
        if (!empty($envDb['name'])) $candidates[] = $envDb;
        foreach ($this->getDbConfigCandidatesFromPhpFiles() as $c) {
            $candidates[] = $c;
        }
        $wpDb = $this->getDbConfigFromWpConfig();
        if (!empty($wpDb['name'])) $candidates[] = $wpDb;

        // Return the first candidate that actually connects via PDO
        foreach ($candidates as $cand) {
            if (empty($cand['name'])) continue;
            try {
                $this->getPdoConnection($cand);
                return $cand;
            } catch (\Exception $e) {
            }
        }
        return !empty($candidates) ? $candidates[0] : ['host' => 'localhost', 'name' => '', 'user' => '', 'pass' => ''];
    }

    private function parseDbPairsFromPhpContent($content)
    {
        // Strip PHP comments so commented-out old credentials don't interfere
        $clean = preg_replace('/\/\*[\s\S]*?\*\//', '', $content);
        $clean = preg_replace('/(^|\s)\/\/[^\r\n]*/', '$1', $clean);
        $clean = preg_replace('/(^|\s)#[^\r\n]*/', '$1', $clean);

        $hostKeys = 'host|servername|server|hostname|db_host|dbhost|database_host';
        $nameKeys = 'dbname|database|db_name|db|db_db|database_name|db_database|name_db';
        $userKeys = 'username|user|db_user|dbuser|db_username|database_user|database_username';
        $passKeys = 'password|pass|db_pass|dbpass|db_password|database_pass|database_password|db_pwd';

        $extractAll = function ($patterns) use ($clean) {
            $vals = [];
            foreach ($patterns as $pat) {
                if (preg_match_all($pat, $clean, $ms)) {
                    foreach ($ms[1] as $v) {
                        $vals[] = $v;
                    }
                }
            }
            return $vals;
        };

        $hosts = $extractAll([
            '/[\'"](?:' . $hostKeys . ')[\'"]\s*=>\s*[\'"]([^\'"]*)[\'"]/i',
            '/\[\s*[\'"](?:' . $hostKeys . ')[\'"]\s*\]\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/\$(?:' . $hostKeys . ')\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/define\s*\(\s*[\'"](?:DB_HOST|HOST|DB_SERVER)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]\s*\)/i',
        ]);
        $names = $extractAll([
            '/[\'"](?:' . $nameKeys . ')[\'"]\s*=>\s*[\'"]([^\'"]*)[\'"]/i',
            '/\[\s*[\'"](?:' . $nameKeys . ')[\'"]\s*\]\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/\$(?:' . $nameKeys . ')\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/define\s*\(\s*[\'"](?:DB_NAME|DB_DATABASE|DB_DB)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]\s*\)/i',
        ]);
        $users = $extractAll([
            '/[\'"](?:' . $userKeys . ')[\'"]\s*=>\s*[\'"]([^\'"]*)[\'"]/i',
            '/\[\s*[\'"](?:' . $userKeys . ')[\'"]\s*\]\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/\$(?:' . $userKeys . ')\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/define\s*\(\s*[\'"](?:DB_USER|DB_USERNAME)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]\s*\)/i',
        ]);
        $passes = $extractAll([
            '/[\'"](?:' . $passKeys . ')[\'"]\s*=>\s*[\'"]([^\'"]*)[\'"]/i',
            '/\[\s*[\'"](?:' . $passKeys . ')[\'"]\s*\]\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/\$(?:' . $passKeys . ')\s*=\s*[\'"]([^\'"]*)[\'"]/i',
            '/define\s*\(\s*[\'"](?:DB_PASS|DB_PASSWORD|DB_PWD)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]\s*\)/i',
        ]);

        // Also detect mysqli_connect(...) or new PDO("mysql:host=...;dbname=...", ...)
        if (preg_match_all('/mysqli_connect\s*\(\s*[\'"]([^\'"]+)[\'"]\s*,\s*[\'"]([^\'"]+)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]\s*,\s*[\'"]([^\'"]+)[\'"]/i', $clean, $ms, PREG_SET_ORDER)) {
            foreach ($ms as $m) {
                $hosts[] = $m[1]; $users[] = $m[2]; $passes[] = $m[3]; $names[] = $m[4];
            }
        }
        if (preg_match_all('/mysql:host=([^;\'"]+);dbname=([^\'"\s;]+)[\'"][^)]*?,\s*[\'"]([^\'"]+)[\'"]\s*,\s*[\'"]([^\'"]*)[\'"]/i', $clean, $ms, PREG_SET_ORDER)) {
            foreach ($ms as $m) {
                $hosts[] = $m[1]; $names[] = $m[2]; $users[] = $m[3]; $passes[] = $m[4];
            }
        }

        $out = [];
        $count = max(count($names), count($users));
        for ($i = 0; $i < $count; $i++) {
            $n = $names[$i] ?? ($names[count($names) - 1] ?? '');
            $u = $users[$i] ?? ($users[count($users) - 1] ?? '');
            $p = $passes[$i] ?? ($passes[count($passes) - 1] ?? '');
            $h = $hosts[$i] ?? ($hosts[count($hosts) - 1] ?? 'localhost');
            if (!empty($n)) {
                $out[] = ['host' => $h ?: 'localhost', 'name' => $n, 'user' => $u, 'pass' => $p];
            }
        }
        // Reverse so live/else branch (often appearing second after localhost check) is also tried
        if (count($out) > 1) {
            $out = array_reverse($out);
        }
        return $out;
    }

    private function getDbConfigCandidatesFromPhpFiles()
    {
        $priorityFiles = [
            'libraries/config.php',
            'admin/lib/config.php',
            'config/config.php',
            'lib/config.php',
            'includes/config.php',
            'inc/config.php',
            'config.php',
            'config/database.php',
            'app/config/database.php',
            'application/config/database.php',
            'system/config/database.php',
        ];
        // Also discover any *config*.php or *database*.php in common config folders (depth <= 2)
        foreach (['config', 'configs', 'lib', 'libraries', 'includes', 'inc', 'admin/lib', 'admin/config', 'app/config', 'application/config'] as $dir) {
            if (!is_dir($dir)) continue;
            $items = @scandir($dir);
            if (!is_array($items)) continue;
            foreach ($items as $it) {
                if ($it === '.' || $it === '..') continue;
                $rel = $dir . '/' . $it;
                if (is_file($rel) && substr(strtolower($it), -4) === '.php' && (stripos($it, 'config') !== false || stripos($it, 'db') !== false || stripos($it, 'database') !== false || stripos($it, 'connect') !== false)) {
                    if (!in_array($rel, $priorityFiles, true)) {
                        $priorityFiles[] = $rel;
                    }
                }
            }
        }

        $candidates = [];
        foreach ($priorityFiles as $cfgPath) {
            if (!is_file($cfgPath) || !is_readable($cfgPath)) continue;
            $content = @file_get_contents($cfgPath);
            if ($content === false) continue;
            foreach ($this->parseDbPairsFromPhpContent($content) as $cand) {
                $candidates[] = $cand;
            }
        }
        return $candidates;
    }

    private function getDbConfigFromWpConfig()
    {
        $db = ['host' => 'localhost', 'name' => '', 'user' => '', 'pass' => ''];
        if (!file_exists('wp-config.php')) return $db;

        $content = file_get_contents('wp-config.php');
        $map = [
            'DB_HOST' => 'host',
            'DB_NAME' => 'name',
            'DB_USER' => 'user',
            'DB_PASSWORD' => 'pass',
        ];
        foreach ($map as $const => $dest) {
            if (preg_match("/define\s*\(\s*['\"]" . $const . "['\"]\s*,\s*['\"]([^'\"]*)['\"]\s*\)/i", $content, $m)) {
                $db[$dest] = $m[1];
            }
        }
        return $db;
    }

    private function getDbConfigFromConfigPhp()
    {
        $cands = $this->getDbConfigCandidatesFromPhpFiles();
        return !empty($cands) ? $cands[0] : ['host' => 'localhost', 'name' => '', 'user' => '', 'pass' => ''];
    }

    private function getDbConfigFromEnv()
    {
        $db = ['host' => 'localhost', 'name' => '', 'user' => '', 'pass' => ''];
        if (!file_exists('.env')) return $db;

        $content = file_get_contents('.env');
        // Strip BOM if present
        $content = preg_replace('/^\xEF\xBB\xBF/', '', $content);
        $lines = explode("\n", str_replace(["\r\n", "\r"], "\n", $content));

        foreach ($lines as $line) {
            $line = trim($line);
            if (!$line || $line[0] === '#') continue;
            if (strpos($line, '=') === false) continue;

            $parts = explode('=', $line, 2);
            $key = strtoupper(trim($parts[0]));
            $val = trim($parts[1]);

            // Smart Comment Handling: Only strip if # is preceded by space or at start
            if (preg_match('/\s+#/', $val, $matches, PREG_OFFSET_CAPTURE)) {
                $val = trim(substr($val, 0, $matches[0][1]));
            }
            // Strip quotes and whitespace
            $val = trim($val, " \t\n\r\0\x0B\"'");

            if (in_array($key, ['DB_HOST', 'DATABASE_HOST'])) $db['host'] = $val;
            else if (in_array($key, ['DB_DATABASE', 'DB_NAME', 'DB_DB', 'DATABASE_NAME'])) $db['name'] = $val;
            else if (in_array($key, ['DB_USERNAME', 'DB_USER', 'DATABASE_USER', 'DATABASE_USERNAME'])) $db['user'] = $val;
            else if (in_array($key, ['DB_PASSWORD', 'DB_PASS', 'DATABASE_PASS', 'DATABASE_PASSWORD'])) $db['pass'] = $val;
        }
        return $db;
    }

    private function getPdoConnection($dbConfig)
    {
        $host = $dbConfig['host'] ?? 'localhost';
        $dbname = $dbConfig['name'] ?? '';
        $user = $dbConfig['user'] ?? '';
        $pass = $dbConfig['pass'] ?? '';

        try {
            $options = [
                PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION,
            ];
            $pdo = new PDO("mysql:host={$host};dbname={$dbname};charset=utf8mb4", $user, $pass, $options);
            $pdo->exec("SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci'");
            $pdo->exec("SET SESSION lock_wait_timeout = 5;");
            return $pdo;
        } catch (PDOException $e) {
            $msg = $e->getMessage();
            if (strpos($msg, '2002') !== false || strpos($msg, 'No such file or directory') !== false) {
                try {
                    $pdo = new PDO("mysql:host=127.0.0.1;dbname={$dbname};charset=utf8mb4", $user, $pass, $options);
                    $pdo->exec("SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci'");
                    $pdo->exec("SET SESSION lock_wait_timeout = 5;");
                    return $pdo;
                } catch (PDOException $e2) {
                    throw new Exception("DEBUG_BRIDGE: Localhost & 127.0.0.1 failed. Error 1: {$msg}. Error 2: " . $e2->getMessage());
                }
            }
            throw new Exception("DEBUG_BRIDGE: PDO Error on [$host]: " . $e->getMessage());
        }
    }

    private function updateEnv($dbConfig, $appConfig)
    {
        $env = '.env';
        if (!file_exists($env)) {
            // Create a fresh .env if missing
            file_put_contents($env, "ENVIRONMENT=production\n");
        }

        $lines = file($env, FILE_IGNORE_NEW_LINES);
        $newLines = [];
        $processedKeys = [];

        $fullUrl = $appConfig['app_url'] ?? '';
        $cleanUrl = "";
        $sitePath = "/";

        if (!empty($fullUrl)) {
            $parsed = parse_url($fullUrl);
            $cleanUrl = ($parsed['scheme'] ?? 'http') . '://' . ($parsed['host'] ?? '');
            $sitePath = '/' . trim($parsed['path'] ?? '', '/') . '/';
            if ($sitePath === '//') $sitePath = '/';
        }

        $keysToUpdate = ['DB_HOST', 'DB_DATABASE', 'DB_NAME', 'DB_DB', 'DB_USERNAME', 'DB_USER', 'DB_PASSWORD', 'DB_PASS', 'RANDOMKEY', 'SITE_PATH', 'APP_URL', 'ENVIRONMENT'];
        if (!empty($appConfig['is_production'])) {
            $keysToUpdate[] = 'TURNSTILE_SITEKEY';
            $keysToUpdate[] = 'TURNSTILE_SECRETKEY';
        }

        foreach ($lines as $line) {
            $trimmed = trim($line);
            if (empty($trimmed)) {
                $newLines[] = $line;
                continue;
            }

            $isComment = (strpos($trimmed, '#') === 0);
            $cleanLine = $isComment ? ltrim($trimmed, '# ') : $trimmed;

            $parts = explode('=', $cleanLine, 2);
            $key = strtoupper(trim($parts[0]));

            // If it's a comment and NOT a key we want to update, keep it as a comment
            if ($isComment && !in_array($key, $keysToUpdate)) {
                $newLines[] = $line;
                continue;
            }

            if (empty($key)) {
                $newLines[] = $line;
                continue;
            }

            $val = isset($parts[1]) ? trim($parts[1]) : '';

            if ($key === 'DB_HOST') {
                $val = "localhost";
            } else if (in_array($key, ['DB_DATABASE', 'DB_NAME', 'DB_DB'])) {
                if (!empty($dbConfig['name'])) $val = $dbConfig['name'];
            } else if (in_array($key, ['DB_USERNAME', 'DB_USER'])) {
                if (!empty($dbConfig['user'])) $val = $dbConfig['user'];
            } else if (in_array($key, ['DB_PASSWORD', 'DB_PASS'])) {
                if (!empty($dbConfig['pass'])) $val = $dbConfig['pass'];
            } else if ($key === 'RANDOMKEY' && !empty($appConfig['random_key'])) {
                $val = $appConfig['random_key'];
            } else if ($key === 'SITE_PATH') {
                $val = $sitePath;
            } else if ($key === 'APP_URL' && !empty($cleanUrl)) {
                $val = $cleanUrl . '${SITE_PATH}';
            } else if ($key === 'ENVIRONMENT') {
                $val = "production";
            } else if ($key === 'TURNSTILE_SITEKEY' && !empty($appConfig['is_production'])) {
                if (!empty($appConfig['turnstile_sitekey'])) $val = $appConfig['turnstile_sitekey'];
            } else if ($key === 'TURNSTILE_SECRETKEY' && !empty($appConfig['is_production'])) {
                if (!empty($appConfig['turnstile_secretkey'])) $val = $appConfig['turnstile_secretkey'];
            }

            $newLines[] = "{$key}={$val}";
            $processedKeys[] = $key;
        }

        // Add missing keys
        if (!in_array('DB_DATABASE', $processedKeys) && !empty($dbConfig['name'])) $newLines[] = "DB_DATABASE=" . $dbConfig['name'];
        if (!in_array('DB_USERNAME', $processedKeys) && !empty($dbConfig['user'])) $newLines[] = "DB_USERNAME=" . $dbConfig['user'];
        if (!in_array('DB_PASSWORD', $processedKeys) && !empty($dbConfig['pass'])) $newLines[] = "DB_PASSWORD=" . $dbConfig['pass'];
        if (!in_array('DB_HOST', $processedKeys)) $newLines[] = "DB_HOST=localhost";
        if (!in_array('ENVIRONMENT', $processedKeys)) array_unshift($newLines, "ENVIRONMENT=production");
        if (!empty($appConfig['is_production']) && !empty($appConfig['turnstile_sitekey'])) {
            if (!in_array('TURNSTILE_SITEKEY', $processedKeys)) $newLines[] = "TURNSTILE_SITEKEY=" . $appConfig['turnstile_sitekey'];
            if (!in_array('TURNSTILE_SECRETKEY', $processedKeys)) $newLines[] = "TURNSTILE_SECRETKEY=" . $appConfig['turnstile_secretkey'];
        }

        file_put_contents($env, implode(PHP_EOL, $newLines));
    }

    private function updateConfigPhp($dbConfig, $appConfig)
    {
        $cfgPath = 'libraries/config.php';
        if (!file_exists($cfgPath)) return false;
        $content = file_get_contents($cfgPath);

        $fullUrl = $appConfig['app_url'] ?? '';
        $sitePath = "/";
        $hasSsl = !empty($appConfig['ssl']) || (strpos($fullUrl, 'https://') === 0);

        if (!empty($fullUrl)) {
            $parsed = parse_url($fullUrl);
            $sitePath = '/' . trim($parsed['path'] ?? '', '/') . '/';
            if ($sitePath === '//') $sitePath = '/';
        }

        // Cập nhật biến $http theo SSL nếu có
        $httpVal = $hasSsl ? 'https://' : 'http://';
        $content = preg_replace("/(\\\$http\s*=\s*['\"])[^'\"]*(['\"];)/i", '${1}' . $httpVal . '${2}', $content);

        $updates = [
            'host' => $dbConfig['host'] ?? 'localhost',
            'dbname' => $dbConfig['name'] ?? '',
            'username' => $dbConfig['user'] ?? '',
            'password' => $dbConfig['pass'] ?? '',
            'url' => $sitePath,
            'debug-developer' => false
        ];

        foreach ($updates as $key => $value) {
            if ($key === 'debug-developer') {
                $boolVal = ($value === false || $value === 'false' || $value === 0 || $value === '0') ? 'false' : 'true';
                $pattern = "/(['\"]debug-developer['\"]\s*=>\s*)(true|false|[01])/i";
                if (preg_match($pattern, $content)) {
                    $content = preg_replace($pattern, '${1}' . $boolVal, $content);
                } else {
                    $content = preg_replace("/(['\"]website['\"]\s*=>\s*array\s*\()/", "$1\n\t\t'debug-developer' => " . $boolVal . ",", $content);
                }
                continue;
            }

            if ($value === '' && $key !== 'password') continue;
            $safeVal = str_replace(['\\', '$'], ['\\\\', '\$'], (string)$value);
            $pattern = "/(['\"]" . preg_quote($key, '/') . "['\"]\s*=>\s*)(['\"][^'\"]*['\"]|[0-9]+)/";
            if (preg_match($pattern, $content)) {
                $replacement = is_numeric($value) && !in_array($key, ['password', 'username', 'dbname', 'host']) 
                    ? '${1}' . $value 
                    : '${1}\'' . $safeVal . '\'';
                $content = preg_replace($pattern, $replacement, $content);
            }
        }

        return file_put_contents($cfgPath, $content) !== false;
    }

    private function updateSettingTable($pdo, $appConfig)
    {
        try {
            $stmt = $pdo->query("SELECT id, options FROM table_setting LIMIT 1");
            $row = $stmt->fetch(PDO::FETCH_ASSOC);
            if ($row) {
                $options = json_decode($row['options'] ?? '{}', true);
                if (!is_array($options)) $options = [];

                $options['ip_host'] = !empty($appConfig['smtp_host']) ? $appConfig['smtp_host'] : 'localhost';
                $options['email_host'] = !empty($appConfig['email_user']) ? $appConfig['email_user'] : ($options['email_host'] ?? '');
                $options['password_host'] = !empty($appConfig['email_pass']) ? $appConfig['email_pass'] : ($options['password_host'] ?? '');

                $newOptions = json_encode($options, JSON_UNESCAPED_UNICODE);
                $update = $pdo->prepare("UPDATE table_setting SET options = ? WHERE id = ?");
                $update->execute([$newOptions, $row['id']]);
            }
        } catch (Exception $e) {
            // Silently fail or log for debug
        }
    }

    private function updateHtaccess($appConfig)
    {
        $htaccess = '.htaccess';
        if (!file_exists($htaccess)) {
            file_put_contents($htaccess, "RewriteEngine On\nOptions -Indexes\n");
        }

        $content = file_get_contents($htaccess);
        $sslEnabled = !empty($appConfig['ssl']);
        $skipLock = !empty($appConfig['skip_lock']);

        // 1. Handle SSL Redirection
        if ($sslEnabled) {
            // Fix any wrong direction: RewriteCond %{HTTPS} on → off
            $content = str_ireplace('RewriteCond %{HTTPS} on', 'RewriteCond %{HTTPS} off', $content);

            // Fix any http:// redirect targets → https://
            $content = preg_replace('/(RewriteRule\s+.*?\s+)http:\/\//i', '$1https://', $content);
        } else {
            // Remove existing SSL block if present
            // Remove existing SSL block and standalone HTTPS redirect rules if SSL is disabled
            $content = preg_replace('/# BEGIN RamboWoon SSL.*?# END RamboWoon SSL\s*/is', '', $content);
            $content = preg_replace('/^\s*RewriteCond\s+%\{HTTPS\}\s+off\s*\r?\n\s*RewriteRule\s+.*https:\/\/%\{HTTP_HOST\}.*\r?\n?/im', '', $content);
        }

        // 2. Handle Lock mechanism (DirectoryIndex)
        $content = str_replace('lock.php ', '', $content);
        $content = str_replace(' lock.php', '', $content);

        if (!$skipLock) {
            if (strpos($content, 'DirectoryIndex') !== false) {
                $content = preg_replace('/DirectoryIndex\s+/i', 'DirectoryIndex lock.php ', $content);
            } else {
                $content = "DirectoryIndex lock.php index.php\n" . $content;
            }
        } else {
            if (strpos($content, 'DirectoryIndex') !== false) {
                $content = str_replace('lock.php', '', $content);
            }
        }

        file_put_contents($htaccess, trim($content) . "\n");
    }

    private function removeRecursive($dir)
    {
        if (is_link($dir) || !is_dir($dir)) return @unlink($dir);
        $list = @scandir($dir);
        if (!is_array($list)) return false;
        foreach ($list as $item) {
            if ($item === '.' || $item === '..') continue;
            if (!$this->removeRecursive($dir . DIRECTORY_SEPARATOR . $item)) return false;
        }
        return @rmdir($dir);
    }

    public function deployDb()
    {
        $results = [];
        $results[] = "--- Starting DB-Only Import [Bridge {$this->version}] ---";
        $sqlFile = 'dist.sql';

        $searchPaths = ['.', '..', '../..'];
        foreach ($searchPaths as $path) {
            if (!file_exists($sqlFile) && file_exists($path . '/dist.sql')) {
                $sqlFile = $path . '/dist.sql';
                $results[] = "SQL found in: $sqlFile";
            }
        }

        if (!file_exists($sqlFile)) {
            die(json_encode(['status' => 'error', 'message' => 'Lỗi: Không tìm thấy tệp dist.sql trên server.', 'logs' => $results]));
        }

        $dbConfig = $this->getDbConfig();
        if (empty($dbConfig['name'])) {
            die(json_encode(['status' => 'error', 'message' => 'Lỗi: Không tìm thấy thông tin cấu hình database trên server.', 'logs' => $results]));
        }

        $results[] = "Loaded DB config from server (Host=" . ($dbConfig['host'] ?? 'localhost') . ", DB=" . ($dbConfig['name'] ?? 'none') . ")";
        $isSqlSuccess = false;

        $clearDb = isset($_POST['clear_db']) ? (int)$_POST['clear_db'] : 0;

        try {
            $host = $dbConfig['host'] ?? 'localhost';
            $dbname = $dbConfig['name'] ?? '';
            $user = $dbConfig['user'] ?? '';
            $pass = $dbConfig['pass'] ?? '';

            if ($clearDb) {
                $results[] = "Clearing database tables first...";
                $this->clearDatabase($dbConfig);
            }

            // Prepend lock timeout & disable foreign keys to prevent hangs
            // Ensure target database default charset is utf8mb4 BEFORE importing tables
            try {
                $pdoInit = $this->getPdoConnection($dbConfig);
                $pdoInit->exec("ALTER DATABASE `{$dbname}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
            } catch (\Exception $e) {}

            // Prepend utf8mb4, lock timeout & disable foreign keys to prevent hangs
            $sqlContent = file_exists($sqlFile) ? file_get_contents($sqlFile) : '';
            $prefixSql = "SET SESSION lock_wait_timeout = 5;\nSET FOREIGN_KEY_CHECKS = 0;\n";
            $prefixSql = "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';\nSET CHARACTER SET utf8mb4;\nSET SESSION lock_wait_timeout = 5;\nSET FOREIGN_KEY_CHECKS = 0;\n";
            file_put_contents($sqlFile, $prefixSql . $sqlContent);

            if (function_exists('exec')) {
                $outM = $resM = null;
                @exec('mysql --version 2>&1', $outM, $resM);
                if ($resM === 0) {
                    $passPart = !empty($pass) ? "-p'" . str_replace("'", "'\\''", $pass) . "'" : "";
                    $cmd = "mysql --host={$host} --user={$user} {$passPart} --default-character-set=utf8mb4 {$dbname} < \"{$sqlFile}\" 2>&1";
                    @exec($cmd, $importOut, $importRes);
                    if ($importRes === 0) {
                        $results[] = "Database imported via system mysql command";
                        $isSqlSuccess = true;
                    } else {
                        $results[] = "System mysql import FAILED, falling back to PDO...";
                    }
                }
            }

            if (!$isSqlSuccess) {
                $pdo = $this->getPdoConnection($dbConfig);
                $pdo->exec("SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';");
                $pdo->exec("SET CHARACTER SET utf8mb4;");
                if ($this->importSqlFileViaPdo($pdo, $sqlFile)) {
                    $results[] = "Database imported successfully via streaming PDO";
                    $isSqlSuccess = true;
                } else {
                    throw new \Exception("Streaming PDO SQL import failed");
                }
            }
        } catch (\Exception $e) {
            die(json_encode(['status' => 'error', 'message' => 'Lỗi import DB: ' . $e->getMessage(), 'logs' => $results]));
        }

        if ($isSqlSuccess) {
            try {
                $pdo = $this->getPdoConnection($dbConfig);
                $this->normalizeDatabaseCollation($pdo);
                $results[] = "Normalized database collation to utf8mb4_unicode_ci";
            } catch (\Exception $e) {}
            @unlink($sqlFile);
            echo json_encode(['status' => 'success', 'logs' => $results]);
        } else {
            echo json_encode(['status' => 'error', 'message' => 'Không thể import database.', 'logs' => $results]);
        }
        exit;
    }

    public function checkDb()
    {
        header('Content-Type: application/json');

        $dbRaw = $_POST['db_config'] ?? null;
        if (!$dbRaw) {
            $rawInput = file_get_contents('php://input');
            if (!empty($rawInput)) {
                parse_str($rawInput, $inputData);
                $dbRaw = $inputData['db_config'] ?? null;
            }
        }

        $dbConfig = json_decode($dbRaw ?? '', true);
        if (empty($dbConfig) || empty($dbConfig['name'])) {
            $dbConfig = $this->getDbConfig();
        }

        if (empty($dbConfig) || empty($dbConfig['name'])) {
            die(json_encode(['status' => 'error', 'message' => 'No database configuration found']));
        }

        try {
            $pdo = $this->getPdoConnection($dbConfig);
            $stmt = $pdo->query("SHOW TABLES");
            $tables = $stmt->fetchAll(PDO::FETCH_COLUMN);
            $hasData = count($tables) > 0;
            echo json_encode(['status' => 'success', 'has_data' => $hasData]);
        } catch (\Exception $e) {
            echo json_encode(['status' => 'error', 'message' => $e->getMessage()]);
        }
        exit;
    }

    private function clearDatabase($dbConfig)
    {
        try {
            $pdo = $this->getPdoConnection($dbConfig);
            $pdo->exec("SET FOREIGN_KEY_CHECKS=0;");

            // Get all tables
            $stmt = $pdo->query("SHOW TABLES");
            $tables = $stmt->fetchAll(PDO::FETCH_COLUMN);

            foreach ($tables as $table) {
                $pdo->exec("DROP TABLE IF EXISTS `{$table}`");
            }

            $pdo->exec("SET FOREIGN_KEY_CHECKS=1;");
            return true;
        } catch (\Exception $e) {
            return false;
        }
    }

    private function importSqlFileViaPdo($pdo, $sqlFile)
    {
        if (!file_exists($sqlFile)) return false;
        
        $fp = fopen($sqlFile, 'r');
        if (!$fp) return false;
        
        $query = '';
        $pdo->exec("SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci';");
        $pdo->exec("SET CHARACTER SET utf8mb4;");
        $pdo->exec("SET FOREIGN_KEY_CHECKS=0;");
        $pdo->exec("SET SESSION lock_wait_timeout = 5;");
        
        while (($line = fgets($fp)) !== false) {
            $trimmed = trim($line);
            if (empty($trimmed) || strpos($trimmed, '--') === 0 || strpos($trimmed, '#') === 0) {
                continue;
            }
            if (strpos($trimmed, '/*') === 0 && strpos($trimmed, '/*!') !== 0) {
                continue;
            }
            
            $query .= $line;
            
            if (substr(rtrim($trimmed), -1) === ';') {
                try {
                    $pdo->exec($query);
                } catch (\Exception $e) {
                    // Fail silently or log
                }
                $query = '';
            }
        }
        fclose($fp);
        $pdo->exec("SET FOREIGN_KEY_CHECKS=1;");
        return true;
    }

    private function normalizeDatabaseCollation($pdo)
    {
        try {
            $dbName = $pdo->query("SELECT DATABASE()")->fetchColumn();
            if (!$dbName) return;
            $pdo->exec("ALTER DATABASE `$dbName` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
            $tables = $pdo->query("SHOW TABLES")->fetchAll(PDO::FETCH_COLUMN);
            foreach ($tables as $table) {
                $pdo->exec("ALTER TABLE `$table` CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
            }
        } catch (\Exception $e) {
            // Fail silently
        }
    }

    private function clearFolderContent($dir)
    {
        if (!is_dir($dir)) return;
        foreach (scandir($dir) as $item) {
            if ($item == '.' || $item == '..') continue;
            $path = $dir . DIRECTORY_SEPARATOR . $item;
            if (is_dir($path)) {
                $this->clearFolderContent($path);
                @rmdir($path);
            } else {
                if ($item !== '.gitignore') {
                    @unlink($path);
                }
            }
        }
    }

    private function downloadFile($url, $dest)
    {
        $headers = [];
        if (!empty($this->authToken)) {
            $headers[] = 'X-RBW-Token: ' . $this->authToken;
        }
        if (function_exists('curl_init')) {
            $fp = fopen($dest, 'w+');
            if ($fp) {
                $ch = curl_init();
                curl_setopt($ch, CURLOPT_URL, $url);
                curl_setopt($ch, CURLOPT_FILE, $fp);
                curl_setopt($ch, CURLOPT_TIMEOUT, 300);
                curl_setopt($ch, CURLOPT_SSL_VERIFYPEER, false);
                curl_setopt($ch, CURLOPT_SSL_VERIFYHOST, false);
                if (!empty($headers)) {
                    curl_setopt($ch, CURLOPT_HTTPHEADER, $headers);
                }
                $res = curl_exec($ch);
                curl_close($ch);
                fclose($fp);
                if ($res && file_exists($dest) && filesize($dest) > 0) {
                    return true;
                }
            }
        }

        $opts = [
            'ssl' => [
                'verify_peer' => false,
                'verify_peer_name' => false
            ]
        ];
        if (!empty($this->authToken)) {
            $opts['http'] = [
                'header' => "X-RBW-Token: " . $this->authToken . "\r\n"
            ];
        }
        $context = stream_context_create($opts);
        $content = @file_get_contents($url, false, $context);
        if ($content !== false) {
            file_put_contents($dest, $content);
            return file_exists($dest) && filesize($dest) > 0;
        }
        return false;
    }

    private function postRequest($url, $data)
    {
        $headers = [];
        if (!empty($this->authToken)) {
            $data['_rbw_tk'] = $this->authToken;
            $headers[] = 'X-RBW-Token: ' . $this->authToken;
        }
        $postData = http_build_query($data);
        if (function_exists('curl_init')) {
            $ch = curl_init();
            curl_setopt($ch, CURLOPT_URL, $url);
            curl_setopt($ch, CURLOPT_POST, 1);
            curl_setopt($ch, CURLOPT_POSTFIELDS, $postData);
            curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
            curl_setopt($ch, CURLOPT_TIMEOUT, 600);
            curl_setopt($ch, CURLOPT_SSL_VERIFYPEER, false);
            curl_setopt($ch, CURLOPT_SSL_VERIFYHOST, false);
            if (!empty($headers)) {
                curl_setopt($ch, CURLOPT_HTTPHEADER, $headers);
            }
            $res = curl_exec($ch);
            curl_close($ch);
            if ($res !== false) return $res;
        }

        $httpHeaders = "Content-type: application/x-www-form-urlencoded\r\n";
        if (!empty($this->authToken)) {
            $httpHeaders .= "X-RBW-Token: " . $this->authToken . "\r\n";
        }
        $opts = [
            'http' => [
                'method'  => 'POST',
                'header'  => $httpHeaders,
                'content' => $postData,
                'timeout' => 600
            ],
            'ssl' => [
                'verify_peer' => false,
                'verify_peer_name' => false
            ]
        ];
        $context = stream_context_create($opts);
        return @file_get_contents($url, false, $context);
    }

    private function isSystemTable($tableName)
    {
        $name = strtolower(trim($tableName));
        $preservedTables = [
            'table_setting',
            'table_user',
            'table_lang',
            'table_order_status',
            'table_roles',
            'table_role_has_permissions',
            'table_user_has_permissions',
            'table_user_has_roles',
            'table_properties_list',
            'table_city',
            'table_district',
            'table_ward',
            'table_wards',
        ];
        return in_array($name, $preservedTables, true);
    }

    private function exportDatabase($dbConfig, $outputFile, $clean = false)
    {
        // Nếu không có dbConfig hoặc rỗng tên db, tự đọc từ server
        if (empty($dbConfig) || empty($dbConfig['name'])) {
            $dbConfig = $this->getDbConfig();
        }

        $exportAttempt = function ($cfg) use ($outputFile, $clean) {
            $host = $cfg['host'] ?? 'localhost';
            $dbname = $cfg['name'] ?? '';
            $user = $cfg['user'] ?? '';
            $pass = $cfg['pass'] ?? '';

            if (empty($dbname)) return false;

            if (!$clean && function_exists('exec')) {
                $passPart = !empty($pass) ? ('-p' . escapeshellarg($pass)) : '';
                $cmd = 'mysqldump --host=' . escapeshellarg($host)
                    . ' --user=' . escapeshellarg($user)
                    . ($passPart !== '' ? ' ' . $passPart : '')
                    . ' --single-transaction --quick --no-tablespaces --default-character-set=utf8mb4 --result-file='
                    . escapeshellarg($outputFile) . ' ' . escapeshellarg($dbname) . ' 2>&1';
                $output = [];
                $returnVar = -1;
                @exec($cmd, $output, $returnVar);
                if ($returnVar === 0 && file_exists($outputFile) && filesize($outputFile) > 0) {
                    return true;
                }
            }

            try {
                $pdo = $this->getPdoConnection($cfg);
                if (defined('PDO::MYSQL_ATTR_USE_BUFFERED_QUERY')) {
                    $pdo->setAttribute(\PDO::MYSQL_ATTR_USE_BUFFERED_QUERY, false);
                }
                $fh = @fopen($outputFile, 'wb');
                if (!$fh) return false;
                fwrite($fh, "SET NAMES utf8mb4;\nSET FOREIGN_KEY_CHECKS=0;\n\n");

                $tables = [];
                try {
                    $tStmt = $pdo->query("SHOW FULL TABLES WHERE Table_type = 'BASE TABLE'");
                    if ($tStmt) {
                        while ($tr = $tStmt->fetch(\PDO::FETCH_NUM)) {
                            $tables[] = $tr[0];
                        }
                        $tStmt->closeCursor();
                    }
                } catch (\Exception $e) {
                    $tStmt = $pdo->query("SHOW TABLES");
                    if ($tStmt) {
                        $tables = $tStmt->fetchAll(\PDO::FETCH_COLUMN);
                        $tStmt->closeCursor();
                    }
                }

                foreach ($tables as $table) {
                    $cStmt = $pdo->query("SHOW CREATE TABLE `{$table}`");
                    $create = $cStmt ? $cStmt->fetch(\PDO::FETCH_ASSOC) : null;
                    if ($cStmt) $cStmt->closeCursor();
                    $createSql = $create['Create Table'] ?? '';
                    if (empty($createSql)) continue;

                    fwrite($fh, "DROP TABLE IF EXISTS `{$table}`;\n{$createSql};\n\n");

                    if (!$clean || $this->isSystemTable($table)) {
                        $rStmt = $pdo->query("SELECT * FROM `{$table}`");
                        if ($rStmt) {
                            $batch = [];
                            while ($row = $rStmt->fetch(\PDO::FETCH_NUM)) {
                                $vals = [];
                                foreach ($row as $v) {
                                    $vals[] = is_null($v) ? "NULL" : $pdo->quote($v);
                                }
                                $batch[] = '(' . implode(', ', $vals) . ')';
                                if (count($batch) >= 100) {
                                    fwrite($fh, "INSERT INTO `{$table}` VALUES " . implode(",\n", $batch) . ";\n");
                                    $batch = [];
                                }
                            }
                            if (!empty($batch)) {
                                fwrite($fh, "INSERT INTO `{$table}` VALUES " . implode(",\n", $batch) . ";\n");
                            }
                            $rStmt->closeCursor();
                        }
                        fwrite($fh, "\n");
                    }
                }
                fwrite($fh, "SET FOREIGN_KEY_CHECKS=1;\n");
                fclose($fh);
                return file_exists($outputFile) && filesize($outputFile) > 0;
            } catch (\Exception $e) {
                return false;
            }
        };

        // Lần 1: Thử với config hiện tại
        if (!empty($dbConfig['name']) && $exportAttempt($dbConfig)) {
            return true;
        }

        // Lần 2: Nếu thất bại và config hiện tại khác với server config, fallback tự đọc từ server
        $serverCfg = $this->getDbConfig();
        if (!empty($serverCfg['name']) && $serverCfg !== $dbConfig) {
            if ($exportAttempt($serverCfg)) {
                return true;
            }
        }

        return false;
    }

    private function packageSource($zipFile, $clean = false)
    {
        $baseExcludes = ['.agents', 'bridge.php', 'rbw_fullpkg_', basename(__FILE__), basename($zipFile)];
        $cleanOnlyExcludes = ['dist.zip', 'vite.config.js', 'README.md', '.gitignore', 'package_temp.zip', 'backups'];
        $excludes = $clean ? array_merge($baseExcludes, $cleanOnlyExcludes) : $baseExcludes;
        $mediaExtensions = ['jpg', 'jpeg', 'png', 'gif', 'webp', 'mp4', 'pdf', 'zip', 'rar', 'docx', 'xlsx'];
        $alwaysEmptyFolders = $clean ? ['thumbs', 'watermarks', 'caches', 'compiled'] : [];

        if (function_exists('exec')) {
            $excludeStr = '';
            foreach ($excludes as $ex) {
                $excludeStr .= " -x \"$ex*\" -x \"*/$ex*\"";
            }
            if ($clean) {
                foreach ($alwaysEmptyFolders as $f) {
                    $excludeStr .= " -x \"$f/*\" -x \"*/$f/*\"";
                }
                $excludeStr .= " -x \"*.zip\" -x \"*/*.zip\" -x \"*.rar\" -x \"backups/*\" -x \"*/backups/*\"";
                foreach ($mediaExtensions as $ext) {
                    $excludeStr .= " -x \"upload/*.$ext\" -x \"uploads/*.$ext\" -x \"*/upload/*.$ext\" -x \"*/uploads/*.$ext\"";
                }
            }
            $cmd = "zip -r $zipFile . $excludeStr";
            @exec($cmd, $output, $returnVar);
            if ($returnVar === 0 && file_exists($zipFile) && filesize($zipFile) > 0) {
                return true;
            }
        }

        if (class_exists('ZipArchive')) {
            $zip = new ZipArchive();
            if ($zip->open($zipFile, ZipArchive::CREATE | ZipArchive::OVERWRITE) === true) {
                $addedCount = 0;
                $scanAndAdd = function ($dir) use (&$scanAndAdd, &$zip, $zipFile, $excludes, $mediaExtensions, $alwaysEmptyFolders, $clean, &$addedCount) {
                    $items = @scandir($dir);
                    if (!is_array($items)) return;
                    foreach ($items as $it) {
                        if ($it === '.' || $it === '..') continue;
                        $full = $dir . '/' . $it;
                        $rel = ltrim(str_replace('\\', '/', $full), './');
                        if ($rel === '') continue;

                        $skip = false;
                        foreach ($excludes as $ex) {
                            if (strpos($rel, $ex) === 0 || strpos($rel, '/' . $ex) !== false) {
                                $skip = true;
                                break;
                            }
                        }
                        if ($skip) continue;

                        $isAlwaysEmpty = false;
                        foreach ($alwaysEmptyFolders as $f) {
                            if ($rel === $f || strpos($rel, $f . '/') === 0 || strpos($rel, '/' . $f . '/') !== false || substr($rel, -strlen('/' . $f)) === '/' . $f) {
                                $isAlwaysEmpty = true;
                                break;
                            }
                        }

                        if (is_link($full)) continue;
                        if (is_dir($full)) {
                            if ($isAlwaysEmpty) {
                                @$zip->addEmptyDir($rel);
                                continue;
                            }
                            if (!$clean) {
                                @$zip->addEmptyDir($rel);
                            } else {
                                $isUploadFolder = ($rel === 'upload' || $rel === 'uploads' || strpos($rel, 'upload/') === 0 || strpos($rel, 'uploads/') === 0 || strpos($rel, '/upload') !== false || strpos($rel, '/uploads') !== false);
                                if ($isUploadFolder) {
                                    @$zip->addEmptyDir($rel);
                                }
                            }
                            $scanAndAdd($full);
                        } elseif (is_file($full) && is_readable($full)) {
                            if ($isAlwaysEmpty) continue;
                            if ($clean) {
                                $ext = strtolower(pathinfo($rel, PATHINFO_EXTENSION));
                                if ($ext === 'zip' || $ext === 'rar') continue;
                                $isUploadFolder = (strpos($rel, 'upload/') === 0 || strpos($rel, 'uploads/') === 0 || strpos($rel, '/upload/') !== false || strpos($rel, '/uploads/') !== false);
                                if ($isUploadFolder && in_array($ext, $mediaExtensions, true)) {
                                    continue;
                                }
                            }
                            if (@$zip->addFile($full, $rel)) {
                                $addedCount++;
                                if ($addedCount % 1000 === 0) {
                                    @$zip->close();
                                    if ($zip->open($zipFile, ZipArchive::CREATE) !== true) {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                };
                $scanAndAdd('.');
                @$zip->close();
                return file_exists($zipFile) && filesize($zipFile) > 0;
            }
        }
        return false;
    }

    public function package()
    {
        header('Content-Type: application/json');
        $inputData = [];
        $rawInput = file_get_contents('php://input');
        if (!empty($rawInput)) {
            parse_str($rawInput, $inputData);
        }

        $dbRaw = $_POST['db_config'] ?? ($inputData['db_config'] ?? null);
        $projectName = $_POST['project_name'] ?? ($_GET['project_name'] ?? ($inputData['project_name'] ?? 'package'));
        $projectName = preg_replace('/[^a-zA-Z0-9_-]/', '', $projectName);
        if (empty($projectName)) $projectName = 'package';

        $isFull = !empty($_POST['full']) || !empty($_GET['full']) || !empty($inputData['full']);
        $dbConfig = json_decode($dbRaw ?? '', true);
        if (empty($dbConfig) || empty($dbConfig['name'])) {
            $dbConfig = $this->getDbConfig();
        }

        $requestedSqlName = $_POST['sql_name'] ?? ($_GET['sql_name'] ?? ($inputData['sql_name'] ?? ''));
        $requestedSqlName = basename(str_replace('\\', '/', (string)$requestedSqlName));
        $requestedSqlName = preg_replace('/[^a-zA-Z0-9_.-]/', '', $requestedSqlName);
        if (empty($requestedSqlName) || substr(strtolower($requestedSqlName), -4) !== '.sql') {
            $requestedSqlName = '';
        }

        if ($isFull) {
            @set_time_limit(0);
            @ini_set('memory_limit', '512M');

            $zipFile = $projectName . '_full_' . time() . '.zip';
            $sqlFile = !empty($requestedSqlName) ? $requestedSqlName : (pathinfo($zipFile, PATHINFO_FILENAME) . '.sql');
            @unlink($sqlFile);
            $dbExported = false;
            if (!empty($dbConfig['name'])) {
                $dbExported = $this->exportDatabase($dbConfig, $sqlFile, false);
                if (!$dbExported) {
                    echo json_encode([
                        'status' => 'error',
                        'message' => 'Không thể xuất Database (' . $dbConfig['name'] . ') trên máy chủ.'
                    ]);
                    exit;
                }
            }

            @unlink($zipFile);
            if (!$this->packageSource($zipFile, false)) {
                @unlink($sqlFile);
                echo json_encode(['status' => 'error', 'message' => 'Không thể nén toàn bộ mã nguồn trên máy chủ.']);
                exit;
            }
            @unlink($sqlFile);

            $scriptName = basename($_SERVER['SCRIPT_NAME'] ?? 'bridge.php');
            $scheme = (!empty($_SERVER['HTTPS']) && $_SERVER['HTTPS'] !== 'off') ? 'https://' : 'http://';
            $host = $_SERVER['HTTP_HOST'];
            $uri = $_SERVER['REQUEST_URI'];
            $pos = strpos($uri, $scriptName);
            $baseUri = ($pos !== false) ? substr($uri, 0, $pos) : rtrim(dirname($uri), '/') . '/';
            $demoBaseUrl = $scheme . $host . $baseUri;

            echo json_encode([
                'status' => 'success',
                'url' => $demoBaseUrl . urlencode($zipFile),
                'fallback_url' => $demoBaseUrl . $scriptName . '?action=downloadTemp&file=' . urlencode($zipFile),
                'file' => $zipFile,
                'size' => @filesize($zipFile) ?: 0,
                'db_exported' => $dbExported,
                'db_name' => $dbConfig['name'] ?? ''
            ]);
            exit;
        }

        @set_time_limit(0);
        @ini_set('memory_limit', '512M');

        $requestedSqlName = $_POST['sql_name'] ?? ($_GET['sql_name'] ?? ($inputData['sql_name'] ?? 'dist.sql'));
        $requestedSqlName = basename(str_replace('\\', '/', (string)$requestedSqlName));
        $requestedSqlName = preg_replace('/[^a-zA-Z0-9_.-]/', '', $requestedSqlName);
        if (empty($requestedSqlName) || substr(strtolower($requestedSqlName), -4) !== '.sql') {
            $requestedSqlName = 'dist.sql';
        }
        $sqlFile = $requestedSqlName;
        @unlink($sqlFile);
        $dbExported = false;
        if (!empty($dbConfig['name'])) {
            $dbExported = $this->exportDatabase($dbConfig, $sqlFile, true);
            if (!$dbExported) {
                echo json_encode([
                    'status' => 'error',
                    'message' => 'Không thể export database (' . $dbConfig['name'] . ') trên máy chủ.'
                ]);
                exit;
            }
        }

        $zipFile = $projectName . '_empty_' . time() . '.zip';
        @unlink($zipFile);

        if (!$this->packageSource($zipFile, true)) {
            @unlink($sqlFile);
            echo json_encode(['status' => 'error', 'message' => 'Không thể nén mã nguồn trên máy chủ.']);
            exit;
        }

        @unlink($sqlFile);

        $scriptName = basename($_SERVER['SCRIPT_NAME'] ?? 'bridge.php');
        $scheme = (!empty($_SERVER['HTTPS']) && $_SERVER['HTTPS'] !== 'off') ? 'https://' : 'http://';
        $host = $_SERVER['HTTP_HOST'];
        $uri = $_SERVER['REQUEST_URI'];
        $pos = strpos($uri, $scriptName);
        $baseUri = ($pos !== false) ? substr($uri, 0, $pos) : rtrim(dirname($uri), '/') . '/';
        $demoBaseUrl = $scheme . $host . $baseUri;

        // Trả về URL file tĩnh tải trực tiếp qua Web Server (tránh hoàn toàn PHP execution timeout và 503)
        $downloadUrl = $demoBaseUrl . urlencode($zipFile);
        $fallbackUrl = $demoBaseUrl . $scriptName . '?action=downloadTemp&file=' . urlencode($zipFile);

        echo json_encode([
            'status' => 'success',
            'url' => $downloadUrl,
            'fallback_url' => $fallbackUrl,
            'file' => $zipFile,
            'size' => @filesize($zipFile) ?: 0,
            'db_exported' => $dbExported,
            'db_name' => $dbConfig['name'] ?? ''
        ]);
        exit;
    }

    public function zipItems()
    {
        header('Content-Type: application/json');
        @set_time_limit(0);
        @ini_set('memory_limit', '512M');

        $rawItems = $_POST['items'] ?? '';
        $decoded = json_decode((string)$rawItems, true);
        if (!is_array($decoded) || empty($decoded)) {
            echo json_encode(['status' => 'error', 'message' => 'Danh sách mục cần nén trống.']);
            exit;
        }

        $items = [];
        foreach ($decoded as $it) {
            $s = trim(str_replace('\\', '/', (string)$it), '/');
            if ($s === '' || $s === '.' || $s === '..' || strpos($s, '../') !== false || strpos($s, '/..') !== false) {
                continue;
            }
            if (file_exists($s)) {
                $items[] = $s;
            }
        }
        if (empty($items)) {
            echo json_encode(['status' => 'error', 'message' => 'Không tìm thấy tệp/thư mục hợp lệ trên Host để nén.']);
            exit;
        }

        $zipFile = 'rbw_dl_' . time() . '_' . mt_rand(100, 999) . '.zip';
        @unlink($zipFile);
        $ok = false;

        if (function_exists('exec')) {
            $argParts = [];
            foreach ($items as $it) {
                $argParts[] = escapeshellarg($it);
            }
            $cmd = 'zip -r ' . escapeshellarg($zipFile) . ' ' . implode(' ', $argParts) . ' -x ' . escapeshellarg(basename(__FILE__)) . ' ' . escapeshellarg('rbw_dlzip_*') . ' 2>&1';
            @exec($cmd, $out, $ret);
            if ($ret === 0 && file_exists($zipFile) && filesize($zipFile) > 0) {
                $ok = true;
            }
        }

        if (!$ok && class_exists('ZipArchive')) {
            $zip = new ZipArchive();
            if ($zip->open($zipFile, ZipArchive::CREATE | ZipArchive::OVERWRITE) === true) {
                $addedCount = 0;
                $addRec = function ($path) use (&$addRec, &$zip, $zipFile, &$addedCount) {
                    if (is_link($path)) return;
                    if (is_dir($path)) {
                        @$zip->addEmptyDir($path);
                        $children = @scandir($path);
                        if (!is_array($children)) return;
                        foreach ($children as $ch) {
                            if ($ch === '.' || $ch === '..') continue;
                            $addRec($path . '/' . $ch);
                        }
                    } elseif (is_file($path) && is_readable($path)) {
                        $bn = basename($path);
                        if ($bn === basename(__FILE__) || strpos($bn, 'rbw_dlzip_') === 0 || $bn === $zipFile) return;
                        if (@$zip->addFile($path, $path)) {
                            $addedCount++;
                            if ($addedCount % 1000 === 0) {
                                @$zip->close();
                                if ($zip->open($zipFile, ZipArchive::CREATE) !== true) {
                                    return;
                                }
                            }
                        }
                    }
                };
                foreach ($items as $it) {
                    $addRec($it);
                }
                @$zip->close();
                $ok = file_exists($zipFile) && filesize($zipFile) > 0;
            }
        }

        if (!$ok) {
            @unlink($zipFile);
            echo json_encode(['status' => 'error', 'message' => 'Không thể nén các mục đã chọn trên Host.']);
            exit;
        }

        $scriptName = basename($_SERVER['SCRIPT_NAME'] ?? 'bridge.php');
        $scheme = (!empty($_SERVER['HTTPS']) && $_SERVER['HTTPS'] !== 'off') ? 'https://' : 'http://';
        $host = $_SERVER['HTTP_HOST'];
        $uri = $_SERVER['REQUEST_URI'];
        $pos = strpos($uri, $scriptName);
        $baseUri = ($pos !== false) ? substr($uri, 0, $pos) : rtrim(dirname($uri), '/') . '/';
        $baseUrl = $scheme . $host . $baseUri;

        echo json_encode([
            'status' => 'success',
            'url' => $baseUrl . urlencode($zipFile),
            'fallback_url' => $baseUrl . $scriptName . '?action=downloadTemp&file=' . urlencode($zipFile),
            'file' => $zipFile,
            'size' => @filesize($zipFile) ?: 0,
        ]);
        exit;
    }

    public function downloadTemp()
    {
        $file = $_GET['file'] ?? '';
        $file = basename($file);
        if (preg_match('/^[a-zA-Z0-9_-]+_\d+\.zip$/', $file) && file_exists($file)) {
            @set_time_limit(0);
            @ini_set('memory_limit', '512M');
            while (ob_get_level()) {
                ob_end_clean();
            }

            header('Content-Type: application/zip');
            header('Content-Disposition: attachment; filename="' . $file . '"');
            header('Content-Length: ' . filesize($file));

            $fp = fopen($file, 'rb');
            if ($fp) {
                while (!feof($fp)) {
                    echo fread($fp, 1024 * 1024);
                    flush();
                }
                fclose($fp);
            }
            @unlink($file);
            exit;
        }
        http_response_code(404);
        echo "File not found";
        exit;
    }

    public function cleanupTemp()
    {
        header('Content-Type: application/json');
        $file = $_POST['file'] ?? ($_GET['file'] ?? '');
        $file = basename($file);
        if (preg_match('/^[a-zA-Z0-9_-]+_\d+\.zip$/', $file) && file_exists($file)) {
            @unlink($file);
        }
        echo json_encode(['status' => 'success']);
        exit;
    }

    public function cloudDeploy()
    {
        header('Content-Type: application/json');
        $prodConfigRaw = $_POST['prod_config_b64'] ?? '';
        if (empty($prodConfigRaw)) {
            $rawInput = file_get_contents('php://input');
            if (!empty($rawInput)) {
                parse_str($rawInput, $inputData);
                $prodConfigRaw = $inputData['prod_config_b64'] ?? '';
            }
        }
        if (empty($prodConfigRaw)) {
            echo json_encode(['status' => 'error', 'message' => 'Missing prod_config_b64']);
            exit;
        }
        $prodConfig = json_decode(base64_decode($prodConfigRaw), true);
        if (empty($prodConfig)) {
            echo json_encode(['status' => 'error', 'message' => 'Invalid prod_config payload']);
            exit;
        }

        $dbConfig = $this->getDbConfig();

        $sqlFile = 'dist.sql';
        if (!$this->exportDatabase($dbConfig, $sqlFile, false)) {
            echo json_encode(['status' => 'error', 'message' => 'Bridge Demo: Không thể export database để chuyển giao.']);
            exit;
        }

        $zipFile = 'dist.zip';
        @unlink($zipFile);

        if (!$this->packageSource($zipFile, false)) {
            @unlink($sqlFile);
            echo json_encode(['status' => 'error', 'message' => 'Bridge Demo: Không thể nén mã nguồn để chuyển giao.']);
            exit;
        }

        $scheme = (!empty($_SERVER['HTTPS']) && $_SERVER['HTTPS'] !== 'off') ? 'https://' : 'http://';
        $host = $_SERVER['HTTP_HOST'];
        $uri = $_SERVER['REQUEST_URI'];
        $pos = strpos($uri, 'bridge.php');
        $baseUri = substr($uri, 0, $pos);
        $demoBaseUrl = $scheme . $host . $baseUri;

        $zipUrl = $demoBaseUrl . 'dist.zip';
        $sqlUrl = $demoBaseUrl . 'dist.sql';

        $prodDbConfig = [
            'host' => 'localhost',
            'name' => $prodConfig['db_name'] ?? '',
            'user' => $prodConfig['db_user'] ?? '',
            'pass' => $prodConfig['db_pass'] ?? ''
        ];
        
        $prodAppConfig = [
            'app_url' => $prodConfig['app_url'] ?? '',
            'ssl' => !empty($prodConfig['ssl']),
            'skip_lock' => !empty($prodConfig['skip_lock']),
            'is_production' => true,
            'turnstile_sitekey' => $prodConfig['turnstile_sitekey'] ?? '',
            'turnstile_secretkey' => $prodConfig['turnstile_secretkey'] ?? '',
            'email_user' => $prodConfig['email_user'] ?? '',
            'email_pass' => $prodConfig['email_pass'] ?? '',
            'demo_domain' => $prodConfig['demo_domain'] ?? '',
            'prod_domain' => $prodConfig['prod_domain'] ?? '',
            'random_key' => $prodConfig['random_key'] ?? '',
            'zip_url' => $zipUrl,
            'sql_url' => $sqlUrl
        ];

        $prodBridgeUrl = $prodConfig['app_url'] . "/bridge.php?action=deploy";
        $prodRes = $this->postRequest($prodBridgeUrl, [
            'db_config' => json_encode($prodDbConfig),
            'app_config' => json_encode($prodAppConfig),
            'clear_db' => 1
        ]);

        @unlink($zipFile);
        @unlink($sqlFile);

        $decodedProd = json_decode($prodRes, true);
        if ($decodedProd && isset($decodedProd['status']) && $decodedProd['status'] === 'success') {
            echo json_encode([
                'status' => 'success',
                'logs' => ['Đóng gói sạch mã nguồn tại Demo thành công.', 'Đồng bộ dữ liệu sang Production thành công.'],
                'final' => $decodedProd
            ]);
        } else {
            $msg = $decodedProd['message'] ?? $prodRes;
            echo json_encode([
                'status' => 'error',
                'message' => 'Lỗi tại máy chủ Production: ' . $msg,
                'logs' => ['Đóng gói sạch mã nguồn tại Demo thành công.'],
                'final' => $decodedProd
            ]);
        }
        exit;
    }

    public function scanFiles()
    {
        $input = json_decode(file_get_contents('php://input'), true);
        if (!$input) $input = $_POST;
        if (!empty($input['payload_b64'])) {
            $decodedB64 = json_decode(base64_decode($input['payload_b64']), true);
            if (is_array($decodedB64)) $input = $decodedB64;
        }
        $customExcludes = $input['excludes'] ?? [];
        $includeClearData = !empty($input['include_cleardata']);
        
        $defaultExcludes = [
            'backup', 'backups', 'old', 'olds',
            'bootstrap', 'caches', 'compiled', 'config_contents', 'thumbs', 'upload', 'vendor', 'watermarks', 'watermark', 'logs',
            '.agents', '.git', '.gitignore', '.idea', '.vscode', 'tools', 'docs', 'graphify-out', 'composer.json', 'package-lock.json', 'package.json',
            'assets/caches', 'assets/images/images', 'src/views/templates/layout/backup', 'assets/css/backup',
            'assets/admin/json', 'libraries/config.php'
        ];
        if (!empty($customExcludes) && is_array($customExcludes)) {
            $defaultExcludes = array_unique(array_merge($defaultExcludes, $customExcludes));
        }

        $isPathExcluded = function($relPath) use ($defaultExcludes) {
            $clean = strtolower(trim(str_replace('\\', '/', $relPath), '/'));
            if ($clean === '') return false;
            if (substr($clean, -4) === '.sql' || substr($clean, -4) === '.bak') return true;

            // Loại trừ toàn bộ thư mục & tệp dạng backup, old ở mọi cấp
            $segments = explode('/', $clean);
            foreach ($segments as $segment) {
                if (preg_match('/(^|[_\-.0-9])(backup|backups|back_up|old|olds)([_\-.0-9]|$)/i', $segment)) {
                    return true;
                }
            }

            $firstPart = $segments[0];
            
            foreach ($defaultExcludes as $ex) {
                $exNorm = strtolower(trim(str_replace('\\', '/', $ex), '/'));
                if ($exNorm === '') continue;
                if (strpos($exNorm, '/') === false) {
                    if ($firstPart === $exNorm) return true;
                } else {
                    if ($clean === $exNorm || strpos($clean, $exNorm . '/') === 0) {
                        return true;
                    }
                }
            }
            return false;
        };

        $files = [];
        $root = __DIR__;
        
        $scanDir = function($dir, $relPrefix = '') use (&$scanDir, &$files, $isPathExcluded, $root, $includeClearData) {
            $items = @scandir($dir);
            if ($items === false) return;
            
            foreach ($items as $item) {
                if ($item === '.' || $item === '..') continue;
                
                $path = $dir . '/' . $item;
                $relPath = $relPrefix . $item;
                
                if ($isPathExcluded($relPath)) continue;
                
                if ($relPath === 'bridge.php' || $relPath === 'dist.zip' || $relPath === 'dist.sql' || substr(strtolower($relPath), -4) === '.sql') continue;
                if (!$includeClearData) {
                    if (stripos($relPath, 'cleardata') !== false) continue;
                    if (strtolower(str_replace('\\', '/', $relPath)) === 'src/routes/web.php') {
                        $rc = @file_get_contents($path);
                        if (stripos($rc, 'cleardata') !== false) continue;
                    }
                }
                $excludedFiles = ['readme.md', 'vite.config.js', '.env', '.htaccess', 'data.dat', '.gitignore', 'composer.json', 'package-lock.json', 'package.json'];
                if (in_array(strtolower($item), $excludedFiles)) continue;
                
                if (is_dir($path)) {
                    $scanDir($path, $relPath . '/');
                } else {
                    $size = filesize($path);
                    $files[$relPath] = [
                        'mtime' => filemtime($path),
                        'size' => $size,
                        'md5' => ($size < 2097152) ? md5_file($path) : 'sz_' . $size
                    ];
                }
            }
        };
        
        $scanDir($root);
        
        echo json_encode(['status' => 'success', 'version' => 'v8_secure_bridge', 'files' => $files]);
        exit;
    }

    public function cleanup()
    {
        $clearImages = isset($_GET['clear_images']) && $_GET['clear_images'] == '1';
        $imagesCleared = '';
        if ($clearImages) {
            $imagesDir = __DIR__ . DIRECTORY_SEPARATOR . 'assets' . DIRECTORY_SEPARATOR . 'images' . DIRECTORY_SEPARATOR . 'images';
            if (is_dir($imagesDir)) {
                $this->removeRecursive($imagesDir);
                $imagesCleared = " Đã xóa thư mục assets/images/images trên Demo.";
            }
        }

        echo json_encode(['status' => 'success', 'message' => 'Bridge self-destructed successfully.' . $imagesCleared]);
        $zipFile = 'dist.zip';
        $sqlFile = 'dist.sql';
        @unlink($zipFile);
        @unlink($sqlFile);
        @unlink(__FILE__);
        exit;
    }

    private function clearImages()
    {
        header('Content-Type: application/json');
        $imagesDir = __DIR__ . DIRECTORY_SEPARATOR . 'assets' . DIRECTORY_SEPARATOR . 'images' . DIRECTORY_SEPARATOR . 'images';
        
        if (!is_dir($imagesDir)) {
            die(json_encode(['status' => 'error', 'message' => 'Thư mục hình ảnh không tồn tại trên demo server.']));
        }

        $files = scandir($imagesDir);
        $deletedCount = 0;
        $errors = [];

        foreach ($files as $file) {
            if ($file === '.' || $file === '..') continue;
            $filePath = $imagesDir . DIRECTORY_SEPARATOR . $file;
            if (is_file($filePath)) {
                $ext = strtolower(pathinfo($file, PATHINFO_EXTENSION));
                if (in_array($ext, ['png', 'jpg', 'jpeg', 'gif', 'webp', 'ico'])) {
                    if (@unlink($filePath)) {
                        $deletedCount++;
                    } else {
                        $errors[] = "Không thể xóa: " . $file;
                    }
                }
            }
        }

        die(json_encode([
            'status' => 'success',
            'message' => "Đã dọn dẹp thành công $deletedCount hình ảnh trong thư mục assets/images/images trên demo server.",
            'errors' => $errors
        ]));
    }

    public function getDbSchema()
    {
        header('Content-Type: application/json');
        $dbConfig = $this->getDbConfig();
        if (empty($dbConfig['name'])) {
            echo json_encode(['status' => 'no_db', 'message' => 'Chưa cấu hình Database trên server']);
            exit;
        }

        try {
            $pdo = $this->getPdoConnection($dbConfig);
            $tables = $this->extractDbSchema($pdo);
            echo json_encode([
                'status' => 'success',
                'db_name' => $dbConfig['name'],
                'tables' => $tables
            ]);
        } catch (\Exception $e) {
            echo json_encode(['status' => 'error', 'message' => 'Lỗi đọc Database Remote: ' . $e->getMessage()]);
        }
        exit;
    }

    public function syncDbSchema()
    {
        header('Content-Type: application/json');
        $rawInput = file_get_contents('php://input');
        $data = json_decode($rawInput, true);
        if (!$data) $data = $_POST;
        if (!empty($data['payload_b64'])) {
            $decodedB64 = json_decode(base64_decode($data['payload_b64']), true);
            if (is_array($decodedB64)) $data = $decodedB64;
        }

        $queries = $data['queries'] ?? [];
        if (empty($queries) || !is_array($queries)) {
            echo json_encode(['status' => 'error', 'message' => 'Không có câu lệnh SQL nào để đồng bộ']);
            exit;
        }

        $dbConfig = $this->getDbConfig();
        if (empty($dbConfig['name'])) {
            echo json_encode(['status' => 'error', 'message' => 'Chưa cấu hình Database trên server']);
            exit;
        }

        // BƯỚC 1: SAO LƯU AN TOÀN TRƯỚC TIÊN (BẮT BUỘC)
        $backupDir = __DIR__ . '/backups/db';
        if (!is_dir($backupDir)) {
            @mkdir($backupDir, 0755, true);
        }
        $backupFile = $backupDir . '/db_backup_' . $dbConfig['name'] . '_' . date('Ymd_His') . '.sql';
        $backupOk = $this->exportDatabase($dbConfig, $backupFile, false);

        if (!$backupOk || !file_exists($backupFile) || filesize($backupFile) < 10) {
            die(json_encode([
                'status' => 'error',
                'code' => 'BACKUP_FAILED',
                'message' => 'QUY TRÌNH AN TOÀN BỊ HỦY: Không thể sao lưu Database trên Remote trước khi đồng bộ! Tiến trình lập tức dừng lại để bảo vệ 100% dữ liệu.'
            ]));
        }

        $backupSize = filesize($backupFile);
        $backupRelName = 'backups/db/' . basename($backupFile);

        // BƯỚC 2: THỰC THI CÁC CÂU LỆNH DDL
        $applied = [];
        $errors = [];
        try {
            $pdo = $this->getPdoConnection($dbConfig);
            $pdo->exec("SET FOREIGN_KEY_CHECKS=0;");
            $pdo->exec("SET SESSION lock_wait_timeout = 10;");

            foreach ($queries as $sql) {
                $sql = trim($sql);
                if (empty($sql)) continue;
                try {
                    $pdo->exec($sql);
                    $applied[] = $sql;
                } catch (\Exception $e) {
                    $errors[] = ['sql' => $sql, 'error' => $e->getMessage()];
                }
            }

            $pdo->exec("SET FOREIGN_KEY_CHECKS=1;");
        } catch (\Exception $e) {
            echo json_encode([
                'status' => 'error',
                'message' => 'Lỗi khi thực thi câu lệnh SQL: ' . $e->getMessage(),
                'backup_file' => $backupRelName,
                'backup_size' => $backupSize
            ]);
            exit;
        }

        echo json_encode([
            'status' => 'success',
            'applied_count' => count($applied),
            'error_count' => count($errors),
            'errors' => $errors,
            'backup_file' => $backupRelName,
            'backup_size' => $backupSize,
            'message' => "Đã sao lưu an toàn (" . round($backupSize / 1024, 1) . " KB) và áp dụng thành công " . count($applied) . " thay đổi cấu trúc Database!"
        ]);
        exit;
    }

    private function extractDbSchema($pdo)
    {
        $schema = [];
        $tables = [];
        try {
            $stmt = $pdo->query("SHOW FULL TABLES WHERE Table_type = 'BASE TABLE'");
            $rows = $stmt->fetchAll(\PDO::FETCH_NUM);
            foreach ($rows as $r) $tables[] = $r[0];
        } catch (\Exception $e) {
            try {
                $stmt = $pdo->query("SHOW TABLES");
                $rows = $stmt->fetchAll(\PDO::FETCH_NUM);
                foreach ($rows as $r) $tables[] = $r[0];
            } catch (\Exception $e2) {
                return [];
            }
        }

        foreach ($tables as $tbl) {
            $createSql = '';
            try {
                $cRow = $pdo->query("SHOW CREATE TABLE `{$tbl}`")->fetch(\PDO::FETCH_ASSOC);
                $createSql = $cRow['Create Table'] ?? '';
            } catch (\Exception $e) {}

            $columns = [];
            try {
                $cols = $pdo->query("SHOW FULL COLUMNS FROM `{$tbl}`")->fetchAll(\PDO::FETCH_ASSOC);
                foreach ($cols as $col) {
                    $columns[$col['Field']] = [
                        'field' => $col['Field'],
                        'type' => $col['Type'],
                        'collation' => $col['Collation'],
                        'null' => $col['Null'],
                        'key' => $col['Key'],
                        'default' => $col['Default'],
                        'extra' => $col['Extra'],
                        'comment' => $col['Comment'] ?? ''
                    ];
                }
            } catch (\Exception $e) {}

            $schema[$tbl] = [
                'columns' => $columns,
                'create_sql' => $createSql
            ];
        }
        return $schema;
    }

    public function clearCompiled()
    {
        $deleted = 0;
        $targets = ['compiled', 'bootstrap/cache', 'caches', 'assets/caches'];
        foreach ($targets as $dir) {
            if (is_dir($dir)) {
                $files = @scandir($dir);
                if (is_array($files)) {
                    foreach ($files as $f) {
                        if ($f === '.' || $f === '..' || $f === '.gitignore') continue;
                        $fp = $dir . '/' . $f;
                        if (is_file($fp)) {
                            if (@unlink($fp)) $deleted++;
                        } elseif (is_dir($fp)) {
                            $subFiles = @scandir($fp);
                            if (is_array($subFiles)) {
                                foreach ($subFiles as $sf) {
                                    if ($sf === '.' || $sf === '..' || $sf === '.gitignore') continue;
                                    $sfp = $fp . '/' . $sf;
                                    if (is_file($sfp)) {
                                        if (@unlink($sfp)) $deleted++;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        echo json_encode(['status' => 'success', 'message' => "Đã dọn dẹp $deleted tệp cache compiled.", 'deleted' => $deleted]);
        exit;
    }

    public function extractZip()
    {
        header('Content-Type: application/json');
        @set_time_limit(0);
        @ini_set('memory_limit', '512M');

        $inputData = [];
        $rawInput = file_get_contents('php://input');
        if (!empty($rawInput)) {
            parse_str($rawInput, $inputData);
        }

        $zipParam = $_POST['file'] ?? ($_GET['file'] ?? ($inputData['file'] ?? ''));
        $zipFile = basename(str_replace('\\', '/', (string)$zipParam));
        $zipPath = __DIR__ . DIRECTORY_SEPARATOR . $zipFile;
        if (empty($zipFile) || substr(strtolower($zipFile), -4) !== '.zip') {
            echo json_encode(['status' => 'error', 'message' => 'Tên file ZIP giải nén không hợp lệ.']);
            exit;
        }
        if (!file_exists($zipPath)) {
            echo json_encode(['status' => 'error', 'message' => 'Không tìm thấy file ZIP cần giải nén trên máy chủ: ' . $zipFile]);
            exit;
        }

        $extracted = false;
        $lastErr = '';

        if (function_exists('exec')) {
            $cmd = 'unzip -o ' . escapeshellarg($zipPath) . ' -d ' . escapeshellarg(__DIR__) . ' 2>&1';
            $out = [];
            $ret = -1;
            @exec($cmd, $out, $ret);
            if ($ret === 0) {
                $extracted = true;
            } else {
                $lastErr = trim(implode("\n", array_slice($out, -5)));
            }
        }

        if (!$extracted && class_exists('ZipArchive')) {
            $zip = new ZipArchive();
            $openRes = $zip->open($zipPath);
            if ($openRes === true) {
                if ($zip->extractTo(__DIR__)) {
                    $extracted = true;
                } else {
                    $lastErr = 'ZipArchive extractTo thất bại.';
                }
                $zip->close();
            } else {
                $lastErr = 'Không thể mở file ZIP (ZipArchive code ' . $openRes . ').';
            }
        }

        if ($extracted) {
            @unlink($zipFile);
            echo json_encode(['status' => 'success', 'message' => 'Đã giải nén thành công.']);
        } else {
            echo json_encode([
                'status' => 'error',
                'message' => !empty($lastErr) ? $lastErr : 'Máy chủ không hỗ trợ unzip hoặc ZipArchive.'
            ]);
        }
        exit;
    }

    public function deleteItems()
    {
        header('Content-Type: application/json');
        @set_time_limit(0);
        @ini_set('memory_limit', '512M');

        $baseDir = realpath(__DIR__);
        if ($baseDir === false || $baseDir === '') {
            echo json_encode(['status' => 'error', 'message' => 'Không xác định được thư mục gốc của bridge.']);
            exit;
        }

        $inputData = [];
        $rawInput = file_get_contents('php://input');
        if (!empty($rawInput)) {
            parse_str($rawInput, $inputData);
        }

        $expectedParent = (string)($_POST['expected_parent'] ?? ($inputData['expected_parent'] ?? ''));
        if ($expectedParent !== '' && basename($baseDir) !== $expectedParent) {
            echo json_encode([
                'status' => 'error',
                'message' => 'Từ chối xóa: thư mục thực thi không khớp (' . basename($baseDir) . ' != ' . $expectedParent . ').'
            ]);
            exit;
        }

        $itemsRaw = $_POST['items'] ?? ($inputData['items'] ?? '[]');
        $names = is_array($itemsRaw) ? $itemsRaw : json_decode((string)$itemsRaw, true);
        if (!is_array($names) || empty($names)) {
            echo json_encode(['status' => 'error', 'message' => 'Danh sách mục cần xóa không hợp lệ.']);
            exit;
        }

        $selfName = basename(__FILE__);
        $deleted = 0;
        $failed = [];

        foreach ($names as $rawName) {
            $name = (string)$rawName;
            if ($name === '' || $name === '.' || $name === '..' || strpos($name, '/') !== false || strpos($name, '\\') !== false || strpos($name, "\0") !== false || $name === $selfName) {
                $failed[] = $name;
                continue;
            }
            $target = $baseDir . DIRECTORY_SEPARATOR . $name;
            if (!file_exists($target) && !is_link($target)) {
                continue;
            }
            if (is_link($target)) {
                if (@unlink($target)) {
                    $deleted++;
                } else {
                    $failed[] = $name;
                }
                continue;
            }
            $realTarget = realpath($target);
            if ($realTarget === false || $realTarget === $baseDir || dirname($realTarget) !== $baseDir) {
                $failed[] = $name;
                continue;
            }
            if (is_dir($realTarget) && function_exists('exec')) {
                $cmd = 'rm -rf -- ' . escapeshellarg($realTarget) . ' 2>&1';
                $out = [];
                $ret = -1;
                @exec($cmd, $out, $ret);
            }
            if (file_exists($realTarget) || is_link($realTarget)) {
                $this->removeRecursive($realTarget);
            }
            if (file_exists($target) || is_link($target)) {
                $failed[] = $name;
            } else {
                $deleted++;
            }
        }

        if (!empty($failed)) {
            echo json_encode([
                'status' => 'error',
                'message' => 'Không thể xóa: ' . implode(', ', $failed)
            ]);
        } else {
            echo json_encode(['status' => 'success', 'deleted' => $deleted]);
        }
        exit;
    }
}

// Instantiate and Run the Bridge
$bridge = new RamboWoonBridge($_rbw_tk);
$bridge->run();
