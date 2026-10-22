"""Task-owned, loopback-only disposable MySQL fixture. No production URLs accepted."""
import argparse
import base64
import json
import os
import secrets
import subprocess
import time


def run(arguments, **kwargs):
    return subprocess.run(arguments, check=True, **kwargs)


def provision_sql(password):
    return f"""
CREATE DATABASE IF NOT EXISTS toolbox_p1;
CREATE DATABASE IF NOT EXISTS toolbox_p2;
CREATE USER IF NOT EXISTS 'toolbox_reader'@'%' IDENTIFIED BY '';
CREATE USER IF NOT EXISTS 'toolbox_password_reader'@'%' IDENTIFIED BY '{password}';
ALTER USER 'toolbox_password_reader'@'%' IDENTIFIED BY '{password}';
GRANT SELECT ON toolbox_p1.* TO 'toolbox_reader'@'%';
GRANT SELECT ON toolbox_p2.* TO 'toolbox_reader'@'%';
GRANT SELECT ON toolbox_p1.* TO 'toolbox_password_reader'@'%';
USE toolbox_p2;
SET SESSION sql_mode='';
CREATE TABLE IF NOT EXISTS value_types(id BIGINT UNSIGNED PRIMARY KEY, signed_value BIGINT, exact_value DECIMAL(65,30), missing_value TEXT NULL, zero_date DATE, date_time DATETIME(6), duration TIME(6), timestamp_value TIMESTAMP(6), binary_value VARBINARY(32), text_value TEXT, json_value JSON, bit_value BIT(64));
INSERT IGNORE INTO value_types VALUES(18446744073709551615,-9223372036854775808,12345678901234567890123456789012345.123456789012345678901234567890,NULL,'0000-00-00','2024-02-29 12:30:45.123456','-51:04:05.123456','2024-02-29 12:30:45.123456',X'0001FF','中文 O\\'Reilly',JSON_OBJECT('big',18446744073709551615),b'1111111111111111111111111111111111111111111111111111111111111111');
UPDATE value_types SET text_value=CONVERT(0xE4B8ADE69687204F275265696C6C79 USING utf8mb4);
CREATE TABLE IF NOT EXISTS parent(id INT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS child(id INT PRIMARY KEY, parent_id INT, CONSTRAINT child_parent_fk FOREIGN KEY(parent_id) REFERENCES parent(id));
CREATE TABLE IF NOT EXISTS numbers(n INT PRIMARY KEY);
SET SESSION cte_max_recursion_depth=11000;
INSERT IGNORE INTO numbers WITH RECURSIVE seq AS (SELECT 1 n UNION ALL SELECT n+1 FROM seq WHERE n<10050) SELECT n FROM seq;
""" + "".join(f"CREATE TABLE IF NOT EXISTS toolbox_p2.fixture_{index:03}(id INT PRIMARY KEY);\n" for index in range(205))


def table_edit_sql():
    return """
CREATE DATABASE IF NOT EXISTS toolbox_p4 CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci;
GRANT SELECT ON toolbox_p4.* TO 'toolbox_reader'@'%';
GRANT SELECT,INSERT,UPDATE,DELETE,CREATE,ALTER,DROP,INDEX,REFERENCES,CREATE VIEW,SHOW VIEW ON toolbox_p4.* TO 'toolbox_writer'@'%';
CREATE TABLE IF NOT EXISTS toolbox_p4.edit_values(id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY, name VARCHAR(80) NOT NULL, amount DECIMAL(65,30) DEFAULT 0, nullable_value TEXT NULL, long_value MEDIUMTEXT NULL, binary_value VARBINARY(32), created DATETIME(6) DEFAULT CURRENT_TIMESTAMP(6), payload JSON, status ENUM('new','done') NOT NULL DEFAULT 'new', tags SET('a','b') NOT NULL DEFAULT 'a', name_size INT GENERATED ALWAYS AS (CHAR_LENGTH(name)) STORED) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.edit_values(id,name,amount,nullable_value,long_value,binary_value,created,payload) VALUES(1,'first',12345678901234567890123456789012345.123456789012345678901234567890,NULL,REPEAT(CONVERT(0xE4B8AD USING utf8mb4),6000),X'0001FF','2024-02-29 01:02:03.000000',JSON_OBJECT('big',18446744073709551615)),(2,'second',1.25,'',REPEAT('x',1048608),X'FF00','2024-02-29 01:02:03.123456',JSON_OBJECT('value',1)),(9000,'upper fixture',0,NULL,'small',X'00','2024-02-29 01:02:03.000000',NULL);
CREATE TABLE IF NOT EXISTS toolbox_p4.unsigned_key(id BIGINT UNSIGNED PRIMARY KEY,value TEXT) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.unsigned_key VALUES(18446744073709551615,'max unsigned');
CREATE TABLE IF NOT EXISTS toolbox_p4.unique_composite(tenant INT NOT NULL, code VARCHAR(20) NOT NULL, value TEXT NULL, UNIQUE KEY tenant_code(tenant,code)) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.unique_composite VALUES(1,'a','initial');
CREATE TABLE IF NOT EXISTS toolbox_p4.nullable_unique(code VARCHAR(20) NULL UNIQUE,value TEXT) ENGINE=InnoDB;
CREATE TABLE IF NOT EXISTS toolbox_p4.prefix_unique(name VARCHAR(80) NOT NULL,value TEXT,UNIQUE KEY prefix_key(name(4))) ENGINE=InnoDB;
CREATE TABLE IF NOT EXISTS toolbox_p4.keyless(a INT,b TEXT) ENGINE=InnoDB;
CREATE TABLE IF NOT EXISTS toolbox_p4.nontransactional(id INT PRIMARY KEY,value VARCHAR(80)) ENGINE=MyISAM;
CREATE TABLE IF NOT EXISTS toolbox_p4.edit_parent(id INT PRIMARY KEY) ENGINE=InnoDB;
CREATE TABLE IF NOT EXISTS toolbox_p4.edit_child(id INT PRIMARY KEY,parent_id INT NOT NULL,CONSTRAINT edit_parent_fk FOREIGN KEY(parent_id) REFERENCES toolbox_p4.edit_parent(id)) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.edit_parent VALUES(1);
INSERT IGNORE INTO toolbox_p4.edit_child VALUES(1,1);
CREATE TABLE IF NOT EXISTS toolbox_p4.ui_values(id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY, name VARCHAR(80) NOT NULL UNIQUE, nullable_value TEXT NULL, amount DECIMAL(65,30) DEFAULT 0, long_value MEDIUMTEXT, name_size INT GENERATED ALWAYS AS (CHAR_LENGTH(name)) STORED) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.ui_values(id,name,amount,long_value) SELECT id,name,amount,long_value FROM toolbox_p4.edit_values WHERE id IN (1,2);
INSERT IGNORE INTO toolbox_p4.ui_values(id,name) SELECT 999+n,CONCAT('page row ',n) FROM toolbox_p2.numbers WHERE n<=205;
CREATE TABLE IF NOT EXISTS toolbox_p4.temporal_key(id DATETIME(6) PRIMARY KEY,value TEXT) ENGINE=InnoDB;
INSERT IGNORE INTO toolbox_p4.temporal_key VALUES('2024-02-29 01:02:03.000000','initial');
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phase", choices=["2", "3", "4", "5", "6", "7", "8"], default="2")
    parser.add_argument("--mysql-version", choices=["8.4", "8.0"], default="8.4")
    parser.add_argument("--keep", action="store_true", help="Keep the task-owned container for native window acceptance")
    parser.add_argument("--cleanup", action="store_true", help="Remove only the selected, label-verified fixture and anonymous volumes")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    image, name, port = (("mysql:8.4", "tools-desktop-db-p2", 23318) if options.mysql_version == "8.4" else ("mysql:8.0.39", "tools-desktop-db-p2-80", 23319))
    if options.phase == "3":
        name = "tools-desktop-db-p3" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23320 if options.mysql_version == "8.4" else 23321
    if options.phase == "4":
        name = "tools-desktop-db-p4" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23322 if options.mysql_version == "8.4" else 23323
    if options.phase == "5":
        name = "tools-desktop-db-p5" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23324 if options.mysql_version == "8.4" else 23325
    if options.phase == "6":
        name = "tools-desktop-db-p6" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23326 if options.mysql_version == "8.4" else 23327
    if options.phase == "7":
        name = "tools-desktop-db-p7" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23328 if options.mysql_version == "8.4" else 23329
    if options.phase == "8":
        name = "tools-desktop-db-p8" + ("-80" if options.mysql_version == "8.0" else "")
        port = 23330 if options.mysql_version == "8.4" else 23331
    task_label = "database-p" + options.phase
    probe = subprocess.run(["docker", "inspect", name], capture_output=True, text=True, timeout=15)
    exists = probe.returncode == 0
    if exists:
        config = json.loads(probe.stdout)[0]
        if config["Config"]["Labels"].get("toolbox.task") != task_label or config["Config"]["Image"] != image:
            raise RuntimeError("Fixture ownership/image mismatch; refusing to alter the container")
    if options.cleanup:
        if exists:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)
        print(f"Task fixture cleanup complete: {name}")
        return
    created = not exists
    if created:
        run(["docker", "run", "-d", "--name", name, "--label", "toolbox.task=" + task_label, "--cpus=1", "--memory=512m", "--pids-limit=256", "-p", f"127.0.0.1:{port}:3306", "-e", "MYSQL_ALLOW_EMPTY_PASSWORD=yes", image, "--innodb-buffer-pool-size=33554432", "--performance-schema=OFF", "--table-open-cache=128", "--table-definition-cache=400", "--max-connections=32"], stdout=subprocess.DEVNULL, timeout=30)
    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if subprocess.run(["docker", "exec", name, "mysqladmin", "-uroot", "-h127.0.0.1", "--protocol=tcp", "--connect-timeout=2", "ping"], capture_output=True, timeout=8).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError("Isolated MySQL did not become ready")
        password = secrets.token_hex(24)
        run(["docker", "exec", "-i", name, "mysql", "-uroot", "--default-character-set=utf8mb4"], input=provision_sql(password) + ("CREATE DATABASE IF NOT EXISTS toolbox_p3; CREATE USER IF NOT EXISTS 'toolbox_writer'@'%' IDENTIFIED BY ''; GRANT SELECT, INSERT, UPDATE, DELETE, CREATE, ALTER, DROP, INDEX, REFERENCES, CREATE VIEW, SHOW VIEW ON toolbox_p3.* TO 'toolbox_writer'@'%'; CREATE TABLE IF NOT EXISTS toolbox_p3.transaction_values(id INT PRIMARY KEY, value INT NOT NULL) ENGINE=InnoDB;" if options.phase in {"3", "4", "5"} else "") + (table_edit_sql() if options.phase == "4" else "") + ("GRANT ALL PRIVILEGES ON *.* TO 'toolbox_writer'@'%';" if options.phase == "5" else "") + ("CREATE DATABASE IF NOT EXISTS toolbox_p6 CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci; CREATE USER IF NOT EXISTS 'toolbox_schema_writer'@'%' IDENTIFIED BY ''; GRANT SELECT, INSERT, UPDATE, DELETE, CREATE, ALTER, DROP, INDEX, REFERENCES ON toolbox_p6.* TO 'toolbox_schema_writer'@'%'; GRANT SELECT ON toolbox_p6.* TO 'toolbox_reader'@'%'; CREATE TABLE IF NOT EXISTS toolbox_p6.parent_values(tenant INT NOT NULL, code VARCHAR(80) NOT NULL, PRIMARY KEY(tenant,code)) ENGINE=InnoDB; INSERT IGNORE INTO toolbox_p6.parent_values VALUES(1,'parent');" if options.phase == "6" else ""), text=True, stdout=subprocess.DEVNULL, timeout=120)
        if options.phase == "7":
            run(["docker", "exec", "-i", name, "mysql", "-uroot", "--default-character-set=utf8mb4"], input="CREATE DATABASE IF NOT EXISTS toolbox_p7 CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci; CREATE USER IF NOT EXISTS 'toolbox_file_writer'@'%' IDENTIFIED BY ''; GRANT ALL PRIVILEGES ON toolbox_p7.* TO 'toolbox_file_writer'@'%';", text=True, stdout=subprocess.DEVNULL, timeout=30)
        if options.phase == "8":
            run(["docker", "exec", "-i", name, "mysql", "-uroot", "--default-character-set=utf8mb4"], input="CREATE DATABASE IF NOT EXISTS toolbox_p8 CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci; CREATE USER IF NOT EXISTS 'toolbox_p8_reader'@'%' IDENTIFIED BY ''; GRANT SELECT ON toolbox_p8.* TO 'toolbox_p8_reader'@'%';", text=True, stdout=subprocess.DEVNULL, timeout=30)
        environment = os.environ.copy()
        environment["MYSQL_TEST_PORT"] = str(port)
        environment["MYSQL_TEST_PASSWORD"] = password
        if options.phase == "8":
            ca_certificate = run(
                ["docker", "exec", name, "cat", "/var/lib/mysql/ca.pem"],
                capture_output=True,
                timeout=10,
            ).stdout.rstrip(b"\x00")
            environment["MYSQL_TEST_CA_PEM_B64"] = base64.b64encode(ca_certificate).decode("ascii")
        environment["WSLENV"] = environment.get("WSLENV", "") + ":MYSQL_TEST_PORT:MYSQL_TEST_PASSWORD"
        version = run(["docker", "exec", name, "mysql", "-uroot", "-N", "-e", "SELECT VERSION()"], capture_output=True, text=True, timeout=10).stdout.strip()
        print(f"Isolated MySQL {version} ready on 127.0.0.1:{port}; credentials are process-local.", flush=True)
        command = options.command[1:] if options.command[:1] == ["--"] else options.command
        if command:
            run(command, env=environment)
    finally:
        if created and not options.keep:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)


if __name__ == "__main__":
    main()
