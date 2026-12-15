use super::domain::ServiceCategory;
use super::model::ProcessRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub is_development: bool,
    pub development_marked: bool,
    pub evidence: Vec<String>,
    pub category: ServiceCategory,
    pub service_name: Option<String>,
    pub inferred: bool,
}

pub fn classify_process(_process: &ProcessRecord, port: Option<u16>) -> Classification {
    let port_service = port.and_then(common_port_service);
    let is_development = port_service.is_some();
    let evidence = match (port, port_service, is_development) {
        (Some(port), Some((label, _)), true) => {
            vec![format!("常见开发端口：{port}（{label}）")]
        }
        _ => Vec::new(),
    };

    Classification {
        is_development,
        development_marked: false,
        evidence,
        category: port_service
            .map(|(_, category)| category)
            .unwrap_or(ServiceCategory::Other),
        service_name: port_service.map(|(label, _)| label.to_string()),
        inferred: port_service.is_some(),
    }
}

pub fn is_http_candidate(classification: &Classification, port: u16) -> bool {
    classification.category == ServiceCategory::Web
        || matches!(
            port,
            80 | 443
                | 3000
                | 3001
                | 4000
                | 4173
                | 4200
                | 5000
                | 5173
                | 5174
                | 8000
                | 8080
                | 8081
                | 8443
                | 8888
                | 9000
        )
}

pub fn preferred_scheme(port: u16) -> &'static str {
    if matches!(port, 443 | 8443 | 9443) {
        "https"
    } else {
        "http"
    }
}

fn common_port_service(port: u16) -> Option<(&'static str, ServiceCategory)> {
    match port {
        80 | 8080 | 8081 => Some(("HTTP 服务", ServiceCategory::Web)),
        443 | 8443 | 9443 => Some(("HTTPS 服务", ServiceCategory::Web)),
        1234 => Some(("Parcel 开发服务器", ServiceCategory::Web)),
        3000 | 3001 => Some(("Node.js 开发服务器", ServiceCategory::Web)),
        4000 => Some(("本地 Web 服务", ServiceCategory::Web)),
        4173 | 5173 | 5174 => Some(("Vite 开发服务器", ServiceCategory::Web)),
        4200 => Some(("Angular 开发服务器", ServiceCategory::Web)),
        4321 => Some(("Astro 开发服务器", ServiceCategory::Web)),
        5000 | 8000 | 8001 => Some(("Python Web 服务", ServiceCategory::Web)),
        6006 => Some(("Storybook", ServiceCategory::Web)),
        8787 => Some(("Cloudflare Workers 开发服务器", ServiceCategory::Web)),
        8888 => Some(("Jupyter / 本地 Web 服务", ServiceCategory::Web)),
        9000 => Some(("本地 Web 服务", ServiceCategory::Web)),
        1433 => Some(("SQL Server", ServiceCategory::Database)),
        3306 => Some(("MySQL", ServiceCategory::Database)),
        5432 => Some(("PostgreSQL", ServiceCategory::Database)),
        6379 => Some(("Redis", ServiceCategory::Database)),
        9200 => Some(("Elasticsearch", ServiceCategory::Database)),
        27017 => Some(("MongoDB", ServiceCategory::Database)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::port_processes::domain::SystemSourceKind;

    fn process(name: &str, command: &str, project_path: Option<&str>) -> ProcessRecord {
        ProcessRecord {
            application_name: None,
            usage: Default::default(),
            key: "windows:1".to_string(),
            source_kind: SystemSourceKind::Windows,
            source_label: "Windows".to_string(),
            fingerprint: "1:10".to_string(),
            pid: Some(1),
            parent_pid: None,
            container_id: None,
            name: name.to_string(),
            command: Some(command.to_string()),
            executable_path: None,
            application_icon_key: None,
            project_path: project_path.map(str::to_string),
            project_path_source: project_path.map(|_| "进程工作目录".to_string()),
            access_limited: false,
            has_top_level_window: false,
        }
    }

    #[test]
    fn identifies_vite_and_common_port() {
        let result = classify_process(
            &process(
                "node.exe",
                "node vite --host 0.0.0.0",
                Some("E:\\projects\\web"),
            ),
            Some(5173),
        );
        assert!(result.is_development);
        assert_eq!(result.category, ServiceCategory::Web);
        assert_eq!(result.service_name.as_deref(), Some("Vite 开发服务器"));
    }

    #[test]
    fn identifies_common_web_and_database_ports() {
        assert!(classify_process(&process("python.exe", "", None), Some(8000)).is_development);
        assert!(classify_process(&process("java.exe", "", None), Some(8080)).is_development);
        let database = classify_process(&process("mysqld.exe", "mysqld", None), Some(3306));
        assert_eq!(database.category, ServiceCategory::Database);
        assert!(database.is_development);
    }

    #[test]
    fn does_not_use_runtime_command_or_project_path_as_development_evidence() {
        let result = classify_process(
            &process("node.exe", "pnpm vite", Some("E:\\projects\\web")),
            Some(12_345),
        );
        assert!(!result.is_development);
        assert!(result.evidence.is_empty());
    }

    #[test]
    fn ordinary_system_process_is_not_development() {
        let result = classify_process(
            &process("svchost.exe", "svchost.exe -k netsvcs", None),
            Some(135),
        );
        assert!(!result.is_development);
        assert_eq!(result.category, ServiceCategory::Other);
    }
}
