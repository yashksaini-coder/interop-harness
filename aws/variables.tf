variable "region" {
  description = "AWS region. us-east-1 has the cheapest spot prices for the c6a/m6a families."
  type        = string
  default     = "us-east-1"
}

variable "name" {
  description = "Prefix for every resource name. Keep it as peermatrix: peermatrix pushes images to <registry>/peermatrix/<id>, and the deploy policy is scoped to this prefix."
  type        = string
  default     = "peermatrix"
  validation {
    condition     = var.name == "peermatrix"
    error_message = "peermatrix pushes images to <registry>/peermatrix/<id>, so the prefix must stay peermatrix."
  }
}

variable "impl_ids" {
  description = "One ECR repository per unified-testing image id. Filled by impl_ids.auto.tfvars (gen-impl-ids.sh)."
  type        = list(string)
}

variable "instance_type" {
  description = "Runner size. c6a.2xlarge = 8 vCPU / 16 GiB, x86 like upstream's runners."
  type        = string
  default     = "c6a.2xlarge"
}

variable "use_spot" {
  description = "Run as a one-time spot instance (about 55% cheaper than on-demand). If spot capacity is short, set false for that run."
  type        = bool
  default     = true
}

variable "root_volume_gb" {
  description = "Root disk. A cold full build of every image needed 50-70 GB in the sandbox; 100 GB leaves headroom."
  type        = number
  default     = 100
}

variable "max_run_minutes" {
  description = "Hard stop: the instance powers off (and terminates) after this many minutes, whatever it is doing."
  type        = number
  default     = 240
}

variable "unified_testing_repo" {
  description = "Git URL of unified-testing (public, read-only clone)."
  type        = string
  default     = "https://github.com/libp2p/unified-testing.git"
}

variable "unified_testing_ref" {
  description = "Branch or commit to test. Pin a commit for the trial so results compare with the sandbox runs."
  type        = string
  default     = "master"
}

variable "peermatrix_binary_path" {
  description = "Local path of the peermatrix linux x86_64 binary to upload (built with cargo build --release)."
  type        = string
}

variable "yq_binary_path" {
  description = "Local path of a mikefarah yq v4 linux amd64 binary to upload, so the runner downloads nothing from GitHub releases."
  type        = string
}

variable "results_retention_days" {
  description = "Days to keep run results in S3."
  type        = number
  default     = 90
}

variable "images_to_keep" {
  description = "Image tags kept per ECR repository; older fingerprints are deleted by a lifecycle rule."
  type        = number
  default     = 3
}

variable "allow_destroy_with_data" {
  description = "Let terraform destroy delete the bucket and repositories even when they hold results or images. Handy for a trial; set false once it runs for real."
  type        = bool
  default     = true
}

variable "enable_schedules" {
  description = "Create the daily change-lane and weekly full-lane schedules. Off by default so the trial is started by hand only."
  type        = bool
  default     = false
}

variable "daily_cron" {
  description = "EventBridge Scheduler expression for the change lane (UTC)."
  type        = string
  default     = "cron(0 2 * * ? *)"
}

variable "weekly_cron" {
  description = "EventBridge Scheduler expression for the full lane (UTC)."
  type        = string
  default     = "cron(0 3 ? * SUN *)"
}

variable "budget_monthly_usd" {
  description = "Monthly cost budget for resources tagged project=peermatrix-interop. Emails at 80% actual and 100% forecast."
  type        = number
  default     = 20
}

variable "budget_email" {
  description = "Address that gets the budget emails. Leave empty to skip the budget."
  type        = string
  default     = ""
}

variable "dockerhub_secret_arn" {
  description = "Optional: ARN of a Secrets Manager secret you create yourself, JSON {\"username\":..., \"token\":...} with a read-only Docker Hub token. Raises the Docker Hub pull limit for cold builds. Never put the token in terraform files."
  type        = string
  default     = ""
}

variable "enable_ssm" {
  description = "Attach AmazonSSMManagedInstanceCore so you can open a shell with Session Manager (no SSH, no open ports)."
  type        = bool
  default     = true
}
